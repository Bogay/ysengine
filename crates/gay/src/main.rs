//! GAY Engine: write 2D games in YAMLScript; the engine renders with wgpu.
//!
//! ```text
//!   gay run  <game-dir> [--profile] [--profile-out F.json] [--flame F.svg|F.folded] [--trace F.json] [--seed N] [--record FILE] [--history N] [--mute] [--net URL [--players N] [--delay N] [--netcode rollback] [--watch]] [--relay URL] [--name N] [--meta JSON] [--locale CODE] [--vfx-quality Q] [--secrets auto|keychain|file] [--server NAME=URL] [--param NAME=VALUE]
//!   gay edit <dir> [--editor DIR] [--seed N] [--record FILE] [--mute] [--cmd CMDS|-] [--profile ...]
//!   gay token keygen [--hs256] | new --id ID [--name N] [--key KEY] | check TOKEN [--key KEY]
//!   gay replay <game-dir> <FILE>
//!   gay bundle <game-dir> --out DIR|FILE.zip [--web]
//!   gay send <game-dir> NAME=VALUE...   (tell a running game something; crates/gay/src/tools/send.rs)
//!   gay secrets [list] | forget <game-dir|id>   (the secret effect's store; crates/gay-desktop/src/secrets.rs)
//!   gay pkg add|update|install|verify|list|remove <game-dir>|--editor ...   (packages; crates/gay-packages/src/pkg.rs)
//!   gay shot <game-dir> --out FILE.png [--scale N] [--profile] [--profile-out F.json] [--flame F.svg|F.folded] [--trace F.json] [--input FILE] [--ticks N] [--at T1,T2,..] [--seed N] [--state FILE.json] [--saves DIR] [--locale CODE] [--vfx-quality Q]
//!   gay movie <game-dir> --input FILE --out DIR|FILE.gif|FILE.mp4 [--from SECS] [--to SECS] [--fps N] [--scale N] [--mute] [--seed N] [--saves DIR] [--locale CODE] [--vfx-quality Q]
//!   gay vfx-strip <game-dir> <particles> --out FILE.png [--times T1,T2,..] [--seed N] [--cell WxH] [--cols N] [--origin X,Y] [--with JSON] [--burst N] [--vfx-quality Q]
//!   gay test <game-dir> [NAME] [--coverage] [--jobs N] [--limit SECONDS]
//!   gay doc [<dir>|<plugin>...] [--out DIR] [--private] [--no-prelude] [--no-builtin] [--missing]
//!   gay bench [--only NAME,..] [--update] [--tolerance PCT] ...
//!   gay fmt <game-dir|file.ys>... [--check]   (crates/gay-devtools/src/fmt.rs)
//!   gay yarn tag <game-dir> [--check] | strings <game-dir>   (line ids and the string table by hand; crates/gay-devtools/src/yarn.rs)
//!   gay lint <game-dir|script.ys>... [-D|-W|-A RULE]... [--max-line N] [--no-layout] [--strict] [--json] | --rules | --explain RULE   (crates/gay-devtools/src/lint.rs)
//!   gay lsp [--stdio]   (a language server for editors; crates/gay-devtools/src/lsp.rs)
//!   gay server <args..>   (a server app; crates/gay-server/src/cli.rs)
//!   gay licenses [--self | --web] [--yaml]   (src/packages/licenses.rs)
//!   gay sbom <game-dir>|--engine [--web]     (crates/gay-packages/src/sbom.rs)
//!   gay host <game-dir> [--seed N] [--mute]   (a hosted game; see src/host.rs)
//!   gay mcp [<game-dir>] [--seed N] [--read-only] [--live]   (an agent's tools for a game; src/mcp/, crates/gay-mcp)
//!   gay notify-daemon <app-id> [--login]   (Linux: a game's notifications after it closed; crates/gay-desktop/src/notify_os/later.rs)
//! ```


mod render;
mod network;
pub(crate) use network::{net, wt, rollplay};
mod packages;
pub(crate) use packages::licenses;
pub(crate) use gay_packages::{pkg, runtime_packs, sandbox_storage, sbom, bundle};
mod tools;
pub(crate) use tools::{bench, movie, editcmd, devtools, fuzz, mutate, send};
pub(crate) use gay_devtools::{editor_fs, lint, lsp, fmt, doc, vfxstrip, testrun, script, yarn};
mod app;
mod host;
mod host_answers;
mod host_pack;
mod host_saves;
mod launch;
#[cfg(feature = "mcp")]
mod mcp;
mod window_link;
// Remote debugging: a game on another device linked to the editor (#906).
mod remote;
#[cfg(test)]
mod sandbox_tests;

/// Counts the heap in use, for the memory limit of game code (`gay_ys::mem`,
/// `game::set_memory_limit`).
#[global_allocator]
static GLOBAL: gay_ys_host::gay_ys::mem::Counting<mimalloc::MiMalloc> = gay_ys_host::gay_ys::mem::Counting(mimalloc::MiMalloc);

use anyhow::{bail, Context, Result};
use gay_core::{files, game};
use gay_desktop::audio::Audio;
use gay_core::game::Game;
use gay_core::input::Input;
use gay_core::save::Saves;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};
pub(crate) use app::*;

fn main() -> Result<()> {
    // A game a launcher started ends with it (src/launch.rs).
    // Every command that compiles the prelude (load, lint, LSP, doc) skips it.
    game::register_precompiled_prelude();
    // A script's arguments are its own: nothing here reads them.
    if std::env::args().nth(1).as_deref() == Some("script") {
        script::run_with(std::env::args().skip(2).collect(), &remote::client::script_ask);
    }
    // gay-server's arguments are its own too.
    if std::env::args().nth(1).as_deref() == Some("server") {
        #[cfg(feature = "server")]
        gay_server::cli::run(&std::env::args().skip(2).collect::<Vec<_>>(), gay_devtools::server::program);
        #[cfg(not(feature = "server"))]
        bail!("this gay was built without the `server` feature");
        #[cfg(feature = "server")]
        return Ok(());
    }
    take_runtime_flag()?;
    // Game code stops past this (a game's config can change it); the tests
    // run many games in one process, so they leave it off.
    game::set_memory_limit(None);
    if matches!(cli_args().nth(1).as_deref(), Some("--help" | "-h" | "help")) {
        println!("{USAGE}");
        return Ok(());
    }
    if matches!(cli_args().nth(1).as_deref(), Some("--version" | "-V" | "version")) {
        let rev = env!("GAY_ENGINE_GIT_REV");
        let rev = if rev.is_empty() { String::new() } else { format!(" ({rev})") };
        println!("gay-engine {}{rev} (scene/prefab format {}, recording format {})", gay_formats::version::VERSION, gay_formats::version::FILE_FORMAT, gay_formats::version::RECORDING_FORMAT);
        return Ok(());
    }
    if cli_args().nth(1).as_deref() == Some("bundle") {
        return bundle::run(cli_args().skip(2), &licenses::Notices);
    }
    if cli_args().nth(1).as_deref() == Some("secrets") {
        return gay_desktop::secrets::cli(&cli_args().skip(2).collect::<Vec<_>>());
    }
    if cli_args().nth(1).as_deref() == Some("send") {
        return send::run(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("pkg") {
        return pkg::run(cli_args().skip(2), doc::undocumented_in_plugin);
    }
    if cli_args().nth(1).as_deref() == Some("serve") {
        anyhow::bail!("gay serve is gone: the relay is a gay-server app now (gay-server run examples/server/relay; see docs/multiplayer.md, \"Hosting a relay\")");
    }
    if cli_args().nth(1).as_deref() == Some("token") {
        return network::token::token(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("host") {
        return host::serve_child(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("doc") {
        return doc::run(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("fmt") {
        return fmt::run(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("yarn") {
        return yarn::run(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("lint") {
        return lint::run(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("lsp") {
        return lsp::run(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("licenses") {
        return licenses::run(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("sbom") {
        return sbom::run(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("notify-daemon") {
        return gay_desktop::notify_os::daemon(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("bench") {
        return bench::run(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("fuzz") {
        return fuzz::run(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("mutate") {
        return mutate::run(cli_args().skip(2));
    }
    #[cfg(feature = "mcp")]
    if cli_args().nth(1).as_deref() == Some("mcp") {
        return mcp::run(cli_args().skip(2));
    }
    #[cfg(not(feature = "mcp"))]
    if cli_args().nth(1).as_deref() == Some("mcp") {
        bail!("this gay was built without the mcp feature");
    }
    // A bundle made by `gay bundle` starts its game with no arguments.
    if cli_args().len() == 1
        && let Some(dir) = bundle::bundled_game() {
        let a = Args { cmd: "run".into(), dir, test: Default::default(), seed: None, record: None, input: None, out: None, ticks: None, at: vec![], state: None, saves: None, filter: None, mute: false, web: false, renderer: None, settle: None, net: None, watch: false, players: 0, delay: None, netcode: None, relay: None, meta: Default::default(), editor: None, cmds: None, profile: false, history: None, locale: None, movie: Default::default(), vfx_quality: None, strip: Default::default(), prof: Default::default(), secrets: None, servers: vec![], params: vec![], sandboxed: false, allow: Default::default(), remote: None, wallpaper: Default::default() };
        game::set_player_locales(game::system_locales());
        return run_window(a, true).inspect_err(|e| {
            if let Some(p) = gay_desktop::crash::log_error(e) {
                eprintln!("crash log: {}", p.display());
            }
        });
    }
    let args = parse_args()?;
    game::set_mode(&args.cmd);
    game::set_server_overrides(args.servers.clone());
    // A recording plays back in the languages it was made in, since `tr`
    // text can reach the state. shot, movie, test and dump stay on the game's
    // default-locale unless told, so their output doesn't depend on the
    // machine.
    // `env.platform` is that of the recording too.
    let recorded = match (args.cmd.as_str(), &args.input) {
        ("replay" | "shot" | "movie", Some(p)) => read_recording(p).ok(),
        _ => None,
    };
    if let Some(p) = recorded.as_ref().and_then(|r| r.platform.as_deref()) {
        game::set_played_on(p);
    }
    // So are the start parameters, with --param over them.
    let mut params = recorded.as_ref().map(|r| r.params.clone()).unwrap_or_default();
    params.extend(game::params::read(&args.params, &mut |w| gay_formats::note!("warning: --{w}")));
    game::set_start_params(params);
    let recorded = recorded.and_then(|r| r.locales);
    match (&args.locale, recorded, args.cmd.as_str()) {
        (Some(l), _, _) => game::set_player_locales(l.clone()),
        (None, Some(l), _) => game::set_player_locales(l),
        (None, None, "run" | "replay" | "edit") => game::set_player_locales(game::system_locales()),
        _ => {}
    }
    // The load-time lint (the correctness and shadow rules) runs beside the
    // load on its own thread: it prints when done, and shot and test wait
    // for it before they return.
    let part = std::env::var_os(testrun::PART_ENV).is_some();
    let lint = (matches!(args.cmd.as_str(), "run" | "test" | "shot") && !part).then(|| {
        let dir = args.dir.clone();
        std::thread::Builder::new().name("load-lint".into()).stack_size(64 << 20).spawn(move || {
            for w in files::load_findings(&dir) {
                gay_formats::note!("{w}");
            }
        })
    });
    let wait_lint = || {
        if let Some(Ok(h)) = lint {
            let _ = h.join();
        }
    };
    match args.cmd.as_str() {
        "edit" if args.cmds.is_some() => {
            let root = edit_root(&args)?;
            let cmds = args.cmds.clone().unwrap_or_default();
            editcmd::run(args, cmds, root)
        }
        "run" | "replay" | "edit" => run_window(args, false),
        "shot" => {
            let r = shot(args);
            wait_lint();
            r
        }
        "movie" => {
            let out = args.out.clone().context("movie needs --out DIR|FILE.gif|FILE.mp4")?;
            let mut h = Headless::open(&args)?;
            movie::run(&mut h, &out, &args.movie, args.input.is_some(), args.mute, &mut |_, _| {})
        }
        "dump" => dump(args),
        "vfx-strip" => {
            let name = args.filter.clone().context("vfx-strip needs a particle system name: gay vfx-strip <game-dir> <name> --out FILE.png")?;
            let out = args.out.clone().context("vfx-strip needs --out FILE.png")?;
            vfxstrip::run(&args.dir, &name, &out, &args.strip, args.seed, args.vfx_quality)
        }
        "test" if args.web => {
            if !tools::webtest::run(&args)? {
                std::process::exit(1);
            }
            Ok(())
        }
        "test" => {
            let passed = testrun::run(&args.dir, args.filter.as_deref(), args.locale.as_deref(), &args.test);
            wait_lint();
            if !passed? {
                std::process::exit(1);
            }
            Ok(())
        }
        other => bail!("unknown command {other}"),
    }
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    #[test]
    fn finder_psn_arguments() {
        assert!(is_psn("-psn_0_12345"));
        assert!(!is_psn("-psn_") && !is_psn("-psn_x") && !is_psn("--psn_0_1") && !is_psn("examples/games/pong"));
    }

    #[test]
    fn auto_zoom_fits_the_screen() {
        // 480 x 270 on a 1920 x 1080 screen: 3 (1440 x 810); 4 would be 1080 tall.
        assert_eq!(auto_zoom((480, 270), (1920.0, 1080.0)), 3.0);
        // The same game on a 1440 x 900 laptop (a 2880 x 1800 display at 2x): 2.
        assert_eq!(auto_zoom((480, 270), (1440.0, 900.0)), 2.0);
        assert_eq!(auto_zoom((320, 180), (3840.0, 2160.0)), 10.0);
        // Never below 1, even when the game is bigger than the screen.
        assert_eq!(auto_zoom((1280, 720), (1024.0, 600.0)), 1.0);
        assert_eq!(auto_zoom((0, 0), (0.0, 0.0)), 1.0);
    }

    /// After a drop, rollback asks the relay's log from the first tick it
    /// lacks someone's input for, not from the next tick it runs: the
    /// ticks between ran on guesses and still need the real inputs.
    #[test]
    fn rollback_rejoins_from_its_confirmed_frontier() {
        let n = json!({});
        let mut r = net::Rollback::new(0, 2, 2, 8, &n);
        for _ in 0..5 {
            r.local(json!({}));
            let t = r.next;
            r.run(t);
        }
        assert_eq!((r.next, r.confirmed()), (5, 2));
        assert_eq!(Sync::Roll(Box::new(rollplay::RollPlay::new(r))).rejoin_from(), 2);
        let mut l = net::Lockstep::new(0, 2, 2, &n);
        l.take();
        assert_eq!(Sync::Lock(l).rejoin_from(), 1);
    }

    #[test]
    fn run_with_replay_flag_parses_as_replay() {
        let args = parse_args_from(
            ["run", "examples/games/pong", "--replay", "rec.jsonl"]
                .into_iter()
                .map(String::from),
        )
        .unwrap();
        assert_eq!(args.cmd, "replay");
        assert_eq!(args.dir, PathBuf::from("examples/games/pong"));
        assert_eq!(args.input, Some(PathBuf::from("rec.jsonl")));
    }

    #[test]
    fn sandboxed_runs_take_an_allow_list() {
        let parse = |a: &[&str]| parse_args_from(a.iter().map(|s| s.to_string()));
        let a = parse(&["run", "g", "--sandboxed", "--allow", "net,http=a.example", "--allow", "notify"]).unwrap();
        assert!(a.sandboxed && a.allow.net && a.allow.notify && !a.allow.open);
        assert_eq!(a.allow.http, vec!["a.example"]);
        assert!(parse(&["run", "g", "--allow", "net"]).err().unwrap().to_string().contains("--sandboxed"));
        assert!(parse(&["run", "g", "--sandboxed", "--allow", "disk"]).is_err());
        assert!(parse(&["shot", "g", "--sandboxed"]).is_err());
    }

    #[test]
    fn a_wallpaper_is_silent_and_tells_the_game() {
        let parse = |a: &[&str]| parse_args_from(a.iter().map(|s| s.to_string()));
        let fails = |a: &[&str], why: &str| assert!(parse(a).err().unwrap().to_string().contains(why), "{a:?}");
        let a = parse(&["run", "g", "--fps", "15", "--wallpaper", "--screen", "DP-1", "--scale", "0.5"]).unwrap();
        assert!(a.wallpaper.on && a.mute && !a.wallpaper.mouse);
        assert_eq!((a.wallpaper.fps, a.wallpaper.scale, a.wallpaper.screen.as_deref()), (Some(15.0), Some(0.5), Some("DP-1")));
        assert_eq!(a.params, [("wallpaper".to_string(), "1".to_string())]);
        // The player's own say wins.
        let a = parse(&["run", "g", "--wallpaper", "--sound", "--param", "wallpaper=night"]).unwrap();
        assert!(!a.mute);
        assert_eq!(a.params, [("wallpaper".to_string(), "night".to_string())]);
        // A game in a window is as before, and the options alone are a mistake.
        let a = parse(&["run", "g"]).unwrap();
        assert!(!a.wallpaper.on && !a.mute && a.params.is_empty());
        fails(&["run", "g", "--fps", "30"], "--wallpaper");
        fails(&["run", "g", "--mouse"], "--wallpaper");
        fails(&["run", "g", "--always"], "--wallpaper");
        fails(&["run", "g", "--wallpaper", "--net", "ws://h/r"], "--net");
        fails(&["run", "g", "--wallpaper", "--replay", "r.jsonl"], "--replay");
        for bad in [["--fps", "0"], ["--fps", "NaN"], ["--scale", "9"], ["--scale", "x"]] {
            fails(&["run", "g", "--wallpaper", bad[0], bad[1]], bad[0]);
        }
        assert!(parse(&["shot", "g", "--wallpaper"]).is_err());
    }

    #[test]
    fn recording_reads_runtime_version() {
        let p = gay_test_tmp::dir().join(format!("gay_rec_rt_{}.jsonl", std::process::id()));
        std::fs::write(
            &p,
            "{\"format\":1,\"engine\":\"0.1.0\",\"runtime\":\"ysc 0.1.0\",\"seed\":42,\"saves\":{}}\n{\"dt\":0.016}\n",
        )
        .unwrap();
        let rec = read_recording(&p).unwrap();
        assert_eq!(rec.seed, 42);
        assert_eq!(rec.runtime.as_deref(), Some("ysc 0.1.0"));
        assert_eq!(rec.inputs.len(), 1);
        assert_eq!(rec.locales, None, "older recordings have no locales");
        std::fs::write(&p, "{\"seed\":1,\"locales\":[\"fr-CA\",\"en\"]}\n").unwrap();
        assert_eq!(read_recording(&p).unwrap().locales, Some(vec!["fr-CA".to_string(), "en".to_string()]));
        assert_eq!(rec.packs, None, "older recordings don't say which packages");
        std::fs::write(&p, "{\"seed\":1,\"packs\":null}\n").unwrap();
        assert_eq!(read_recording(&p).unwrap().packs, Some(None));
        std::fs::write(&p, "{\"seed\":1,\"packs\":\"0123456789abcdef\"}\n").unwrap();
        assert_eq!(read_recording(&p).unwrap().packs, Some(Some("0123456789abcdef".to_string())));
        let _ = std::fs::remove_file(&p);
    }
}
