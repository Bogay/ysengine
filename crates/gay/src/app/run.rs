//! `gay run` and `gay edit`: a game in a window.

use super::*;
use gay_core::{files, game, notify, platform, plugin_sources, sandbox};

/// `run`, `replay`, `edit`, or a bundled game (`bundled`) in a window.
pub(crate) fn run_window(mut args: Args, bundled: bool) -> Result<()> {
    // `edit <dir>`: the editor game runs, and <dir> is where its files are.
    let edit_root = if args.cmd == "edit" {
        let root = edit_root(&args)?;
        args.dir = editor_dir(&args)?;
        Some(root)
    } else {
        None
    };
    // crash.log goes next to a bundle's saves in the player's data folder
    // (else next to its binary), in the folder being edited, or in the
    // game's folder (crates/gay-desktop/src/crash.rs).
    let is_bundle = edit_root.is_none() && (bundled || bundle::is_bundled_game(&args.dir));
    // A sandboxed game keeps what it writes in a folder of its own, by who
    // it is (crates/gay-core/src/sandbox.rs).
    let storage = if args.sandboxed {
        sandbox::set(args.allow.clone());
        let s = sandbox_storage::Storage::for_game(&args.dir)?;
        eprintln!("sandboxed ({}): {}", s.key, s.dir.display());
        Some(s)
    } else {
        None
    };
    let log_dir = match (&edit_root, is_bundle) {
        _ if storage.is_some() => storage.as_ref().map(|s| s.dir.clone()).unwrap_or_default(),
        (Some(root), _) => root.clone(),
        (None, true) => bundle_data_dir()
            .or_else(|| args.dir.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| args.dir.clone()),
        (None, false) => args.dir.clone(),
    };
    gay_desktop::crash::install(edit_root.as_deref().unwrap_or(&args.dir), &log_dir);
    let mut recording = None;
    let (seed, saves, net_env, replay) = match (&args.cmd[..], &args.input) {
        ("replay", Some(p)) => {
            let r = read_recording(p)?;
            let out = (r.seed, r.saves.clone(), r.net.clone(), Some(r.inputs.clone()));
            recording = Some(r);
            out
        }
        ("replay", None) => bail!("replay needs a recording file"),
        // Online games start from the slots of nobody's disk, so every
        // machine's init sees the same env; their saves still go to the
        // player's own slots.
        _ if args.net.is_some() => (args.seed.unwrap_or_else(time_seed), Saves::online(Some(saves_dir(&args.dir, bundled))), Value::Null, None),
        // The editor's own slots (its settings) are the user's, not the
        // folder's: they live in the user's data folder.
        _ if edit_root.is_some() => (args.seed.unwrap_or_else(time_seed), editor_saves()?, Value::Null, None),
        _ if storage.is_some() => (args.seed.unwrap_or_else(time_seed), Saves::open(&storage.as_ref().map(|s| s.dir.join("saves")).unwrap_or_default())?, Value::Null, None),
        _ => (args.seed.unwrap_or_else(time_seed), Saves::open(&saves_dir(&args.dir, bundled))?, Value::Null, None),
    };
    let start_saves = saves.slots.clone();
    let mut remote_files = None;
    let mut game = match &edit_root {
        // The desktop's own platform: notifications, file dialogs and the
        // game's programs.
        Some(root) => Game::open_edit(Box::new(gay_desktop::os::Desktop::PLAYER.with_hooks(runtime_packs::http_hooks())), &editor_fs::EDITOR, &args.dir, root, seed, saves)?,
        // Linked to an editor: the files it sends lie over the folder (src/remote/sync.rs).
        None if args.remote.is_some() => {
            let files = platform::Overlay::new(gay_desktop::os::Desktop::PLAYER.with_hooks(runtime_packs::http_hooks()), &args.dir);
            remote_files = Some(files.clone());
            Game::open_on(Box::new(files), &args.dir, seed, saves, net_env, Value::Null)?
        }
        None => Game::open_on(Box::new(gay_desktop::os::Desktop::PLAYER.with_hooks(runtime_packs::http_hooks())), &args.dir, seed, saves, net_env, Value::Null)?,
    };
    if let Some(r) = &recording {
        r.check(&game);
    }
    // The editor calls its sources too: its Blender import runs Blender
    // (crates/gay-blender). Its effects aren't recorded.
    if args.cmd == "edit" {
        game.sources.mode = plugin_sources::Mode::Live;
    }
    if args.cmd == "run" {
        game.files.access = files::Access::Write;
        // Only a run sends http requests (crates/gay-http): replays bring the
        // recorded answers. Online, one player sends from settled ticks.
        game.http.live = true;
        game.sources.mode = plugin_sources::Mode::Live;
        // Only a run shows notifications: replays print them. So does a
        // sandboxed game not allowed to show them.
        if !sandbox::denies("notify") {
            game.notify.mode = notify::Mode::Live;
        }
        let bundle_data = match &storage {
            Some(s) => Some(s.dir.clone()),
            None if is_bundle => bundle_data_dir(),
            None => None,
        };
        // A sandboxed game's secrets stay in its own file, not the OS
        // keychain, unless allowed.
        let backend = gay_desktop::secrets::Backend::choose(if sandbox::denies("secrets") { Some("file") } else { args.secrets.as_deref() }).map_err(anyhow::Error::msg)?;
        game.http.public_only = sandbox::current().is_some_and(sandbox::Allow::public_only);
        game.use_secrets(gay_desktop::secrets::file_for(&args.dir, bundle_data).map(|f| Box::new(gay_desktop::secrets::Store::new(f, backend)) as Box<dyn gay_http::SecretStore>));
    }
    // A bundle's game folder may be read-only, shared or replaced by an
    // update: its fs writes go under user://, in the player's data folder
    // next to the saves.
    if let Some(s) = &storage {
        game.files.root_read_only = true;
        game.files.user = Some(s.dir.join("user"));
    } else if is_bundle {
        game.files.root_read_only = true;
        if let Some(d) = bundle_data_dir() {
            eprintln!("user files: {}", d.join("user").display());
            game.files.user = Some(d.join("user"));
        }
    }
    if args.profile {
        game.profile(true);
    }
    if args.prof.trace.is_some() {
        game.profile_trace(true);
    }
    if let Some(r) = args.netcode {
        game.config.rollback = r;
    }
    // Online, the relay keeps players with other package files apart.
    net::set_packs(gay_formats::package::game_packs(&game.dir, &game::wanted_plugins(&platform::Native, &game.dir).0));
    net::set_seats(game.config.open_seats);
    let mut net_play = None;
    if let Some(url) = &args.net {
        if let Some(e) = &game.error {
            bail!("the game does not load: {e}");
        }
        // A seat this machine held in the room (the engine closed, or
        // crashed, mid-game) is taken back.
        let secrets = net::Secrets::for_room(url, &game.config.title);
        let wants = wanted_rollback(&game, true);
        let delay = args.delay.unwrap_or(if wants.is_some() { net::ROLLBACK_DELAY } else { net::DEFAULT_DELAY });
        // How many players a room waits for before it starts (--players):
        // 2, or 1 for a game with open seats, which others join as it plays.
        let start_with = match args.players {
            0 if game.config.open_seats.is_some() => 1,
            0 => 2,
            n => n,
        };
        let joined = match args.watch {
            true => net::watch_with(url, &game.config.title, wants.is_some(), &args.meta)?,
            false => net::join_with(url, &game.config.title, start_with, delay, wants.is_some(), &secrets.all(), &args.meta)?,
        };
        // A spectator never guesses: it runs the ticks every player's
        // input is in for (a window of 0 plays lockstep).
        let rollback = rollback_mode(&game, &joined.start).map(|w| if joined.watching() { 0 } else { w });
        game.seed = joined.start.get("seed").and_then(Value::as_u64).context("start without a seed")?;
        let players = joined.start.get("players").and_then(Value::as_u64).unwrap_or(start_with as u64) as usize;
        game.net = net::net_env(joined.me, players, &joined.start);
        let newcomer = joined.welcome["joined"] == true;
        let secrets = (!args.watch).then_some(secrets);
        let np = NetPlay::new(joined, url.clone(), game.config.title.clone(), None, secrets, rollback);
        // Back in a match we left: init's settled effects (http) went out the first time.
        game.catching_up = np.catching_up();
        game.start();
        game.catching_up = false;
        if np.watching {
            let how = if np.catching_up() { format!("catching up to tick {}", np.catch_up) } else { "from the start".into() };
            gay_formats::note_out!("[net] watching {} players, {how}", np.sync.players());
        } else if np.catching_up() {
            let how = if newcomer { "in" } else { "back" };
            gay_formats::note_out!("[net] {how} as player {}: catching up to tick {}", np.sync.me() + 1, np.catch_up);
        } else {
            gay_formats::note_out!("[net] go: player {} of {}, {} ticks of input delay{}", np.sync.me() + 1, np.sync.players(), np.sync.delay(),
                if np.sync.rollback() { ", rollback" } else { "" });
        }
        net_play = Some(np);
    }
    // A relay without a room: the game starts in the relay's lobby.
    // A sandboxed game goes online only when allowed.
    let relay = args.relay.clone().or_else(|| game.config.relay.clone().filter(|_| !sandbox::denies("net"))).filter(|_| args.net.is_none() && args.cmd == "run" && !args.wallpaper.on);
    let lobby = relay.map(|r| {
        let mut l = net::Lobby::new(&r, &game.config.title);
        l.rollback = wanted_rollback(&game, true).is_some();
        l.meta = args.meta.clone();
        l
    });
    if let Some(l) = &lobby {
        println!("[lobby] relay {}", l.shown_relay());
        game.lobby = l.env(None);
        game.start();
    }
    let seed = game.seed;
    gay_desktop::crash::set_title(&game.config.title);
    gay_formats::note_out!("GAY Engine: {} (seed {seed}, {})", game.config.title, game.runtime_version());
    let record = match &args.record {
        Some(p) => {
            let mut f = std::fs::File::create(p)?;
            writeln!(f, "{}", recording_head(&game, &json!(start_saves)))?;
            Some(f)
        }
        None => None,
    };
    // Only a run links to an editor: a replay plays its recording.
    let remote = match &args.remote {
        Some(_) if args.cmd != "run" => bail!("--remote is for gay run"),
        Some(url) => Some(crate::remote::Remote::connect(url)?),
        None => None,
    };
    let why_no_take = if args.net.is_some() || lobby.is_some() {
        Some("an online game keeps none")
    } else if args.remote.is_some() {
        Some("a game linked to an editor (--remote) keeps none")
    } else if args.wallpaper.on {
        Some("a wallpaper, which runs for days, keeps none")
    } else {
        None
    };
    let take = (args.cmd == "run").then(|| TakeKeeper::new(&game, &json!(start_saves), why_no_take));
    let layer = args.wallpaper.on || (args.cmd == "run" && game.config.floating && floats());
    let mut event_loop = if layer { None } else { Some(event_loop(game.config.window_moves)?) };
    let cursors = gay_desktop::windowfx::Cursors::new(game.dir.join("assets"));
    let mut hosts = host::Hosts::new(seed);
    hosts.mute = args.cmd == "replay" || args.mute;
    // Replays and recordings wait for every answer, so hosted games advance
    // the same way each time; a plain run never stalls on a hosted game.
    hosts.wait = args.cmd == "replay" || args.record.is_some();
    // Hosted games' own requests go out only in a run, as the game's do.
    hosts.live = args.cmd == "run";
    if edit_root.is_some() {
        // An editor opens games in the folder it edits (game.files.root).
        hosts.root = game.files.root.clone();
    } else {
        hosts.game_dir = Some(game.dir.clone());
    }
    let instance = gay_render::gpu::instance_for(game.config.looks.transparent);
    let window_moves = game.config.window_moves;
    let mut app = App {
        game,
        instance,
        win: None,
        input: Input::default(),
        gamepads: gay_desktop::gamepad::Gamepads::open(),
        cursors,
        clock: Clock::default(),
        view_late: false,
        dirty: true,
        last_reload_check: Instant::now(),
        record,
        take,
        audio: if args.cmd == "replay" || args.mute { Audio::silent() } else { Audio::open(args.dir.join("assets")) },
        replay,
        reported_error: None,
        dev: Default::default(),
        screen: None,
        cfg_fullscreen: false,
        desk: gay_desktop::desk::Desk::new(window_moves),
        net: net_play,
        lobby,
        offline_saves: None,
        last_lobby: Value::Null,
        quiet: false,
        clipboard: Default::default(),
        mods: Default::default(),
        ask_close: false,
        close_asked: false,
        closing: false,
        content_scale: 1.0,
        hosts,
        link: window_link::Link::start(),
        remote,
        kept: None,
        own_slots: None,
        remote_files,
        agent: agent::Agent::of(edit_root),
        reported_draw: Default::default(),
        bundled,
        player_error: None,
        wallpaper: layer,
        crashed: None,
        fatal: None,
        crash_test: gay_desktop::crash::test_panic_tick(),
        crash_frames: 0,
        vfx_quality: args.vfx_quality,
    };
    app.game.history = args.history.or(app.game.config.history).unwrap_or(devtools::HISTORY).min(devtools::HISTORY);
    app.audio.quiet = args.wallpaper.on;
    if layer {
        // No key reaches it, so F2 can't go back.
        app.game.history = 0;
    }
    app.game.history_bytes = devtools::HISTORY_BYTES;
    app.dev_snapshot(None);
    // Not run_app, which keeps the app: what the run left is looked at below.
    match &mut event_loop {
        Some(l) => l.run_on_demand_ext().context(NO_DISPLAY)?.run_app_on_demand(&mut app)?,
        None => run_wallpaper(&mut app, &args.wallpaper)?,
    }
    if args.profile {
        let gpu = app.win.as_mut().map(|w| w.gpu.gpu_time_take(true));
        finish_profile(&mut app.game, &args.prof, gpu, &app.dev.meter.frames)?;
    }
    match app.fatal.take() {
        // A panic was logged by the hook; an error (no window or GPU) is
        // logged here.
        Some(e) => {
            if let Some(p) = gay_desktop::crash::log_error(&e) {
                eprintln!("crash log: {}", p.display());
            }
            Err(e)
        }
        None => Ok(()),
    }
}

#[cfg(target_os = "linux")]
fn run_wallpaper(app: &mut App, w: &Wallpaper) -> Result<()> {
    let c = &app.game.config;
    let size = |n: u32| ((f64::from(n) * c.zoom).round() as u32).max(1);
    let float = (!w.on).then(|| (size(c.width), size(c.height)));
    let opts = gay_desktop::wallpaper::Opts {
        screen: w.screen.clone(),
        fps: if float.is_some() { None } else { Some(w.fps.unwrap_or(30.0)) },
        scale: w.scale,
        cover: (!c.resizable && float.is_none()).then(|| f64::from(c.width.max(1)) / f64::from(c.height.max(1))),
        mouse: w.mouse,
        always: w.always || float.is_some(),
        float,
    };
    let done = gay_desktop::wallpaper::run(app, &opts);
    if done.is_err() {
        // The desktop may be gone, and graphics drivers crash when they let go of a surface on it.
        std::mem::forget(app.win.take());
    }
    done.map_err(anyhow::Error::msg)
}

/// Whether a floating window is a layer surface here, and not one of winit's.
fn floats() -> bool {
    #[cfg(target_os = "linux")]
    return gay_desktop::wallpaper::can_float();
    #[cfg(not(target_os = "linux"))]
    false
}

#[cfg(not(target_os = "linux"))]
fn run_wallpaper(_: &mut App, _: &Wallpaper) -> Result<()> {
    bail!("--wallpaper works on Linux only")
}
