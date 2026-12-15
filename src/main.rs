//! GAY Engine: write 2D games in YAMLScript; the engine renders with wgpu.
//!
//!   gay run  <game-dir> [--profile] [--profile-out F.json] [--flame F.svg|F.folded] [--trace F.json] [--seed N] [--record FILE] [--history N] [--mute] [--net URL [--players N] [--delay N] [--netcode rollback] [--watch]] [--relay URL] [--name N] [--meta JSON] [--locale CODE] [--vfx-quality Q] [--secrets auto|keychain|file] [--server NAME=URL]
//!   gay edit <dir> [--editor DIR] [--seed N] [--record FILE] [--mute] [--cmd CMDS|-]
//!   gay serve [--port N] [--host ADDR] [--token T] [--jwt-key KEY [--jwt-issuer ISS] [--jwt-audience AUD]] [--rejoin-timeout SECONDS] [--stats SECONDS] [--max-rooms N] [--max-connections N] [--max-per-ip N] [--lag MS [--jitter MS] [--lag-seed N]]
//!   gay token keygen [--hs256] | new --id ID [--name N] [--key KEY] | check TOKEN [--key KEY]
//!   gay replay <game-dir> <FILE>
//!   gay bundle <game-dir> --out DIR|FILE.zip [--web]
//!   gay secrets [list] | forget <game-dir|id>   (the secret effect's store; src/secrets.rs)
//!   gay pkg add|update|install|verify|list|remove <game-dir>|--editor ...   (packages; src/pkg.rs)
//!   gay shot <game-dir> --out FILE.png [--scale N] [--profile] [--profile-out F.json] [--flame F.svg|F.folded] [--trace F.json] [--input FILE] [--ticks N] [--at T1,T2,..] [--seed N] [--state FILE.json] [--saves DIR] [--locale CODE] [--vfx-quality Q]
//!   gay movie <game-dir> --input FILE --out DIR|FILE.gif|FILE.mp4 [--from SECS] [--to SECS] [--fps N] [--scale N] [--mute] [--seed N] [--saves DIR] [--locale CODE] [--vfx-quality Q]
//!   gay vfx-strip <game-dir> <particles> --out FILE.png [--times T1,T2,..] [--seed N] [--cell WxH] [--cols N] [--origin X,Y] [--with JSON] [--burst N] [--vfx-quality Q]
//!   gay test <game-dir> [NAME]
//!   gay doc [<dir>|<plugin>...] [--out DIR] [--private] [--no-prelude] [--no-builtin] [--missing]
//!   gay bench [--only NAME,..] [--update] [--tolerance PCT] ...
//!   gay fmt <game-dir|file.ys>... [--check]   (src/fmt.rs)
//!   gay lint <game-dir|script.ys>... [-D|-W|-A RULE]... [--max-line N] [--no-layout] [--strict] [--json] | --rules | --explain RULE   (src/lint.rs)
//!   gay lsp [--stdio]   (a language server for editors; src/lsp.rs)
//!   gay licenses [--self | --web] [--yaml]   (src/licenses.rs)
//!   gay sbom <game-dir>|--engine [--web]     (src/sbom.rs)
//!   gay host <game-dir> [--seed N] [--mute]   (a hosted game; see src/host.rs)
//!   gay notify-daemon <app-id> [--login]   (Linux: a game's notifications after it closed; src/notify/later.rs)

mod atlas;
mod audio;
// Shared with web/engine, which uses the parts the desktop doesn't (to_json, mute, ...).
#[allow(dead_code)]
mod audio_rules;
mod auth;
mod bench;
mod bundle;
mod capabilities;
mod desk;
mod fmt;
mod licenses;
mod lint;
mod load;
mod load_media;
mod load_archive;
mod lsp;
mod clipboard;
mod cache;
mod config_keys;
mod crash;
mod devtools;
mod dialogs;
mod doc;
mod draw;
mod editcmd;
mod files;
mod frames;
mod fs_check;
mod fonts;
mod sysfont;
mod game;
mod gamepad;
mod gpu;
mod host;
mod host_input;
mod http;
mod input;
mod keys;
mod mesh;
mod movie;
mod net;
mod node;
mod notify;
mod opener;
#[cfg(test)]
mod packed;
mod pack_exports;
mod pack_override;
mod packs;
mod package;
mod pkg;
mod pack_check;
mod launch;
mod runtime_packs;
mod sandbox;
mod registry;
mod netcode;
mod particles_gpu;
mod relay;
mod rollplay;
mod wire;
mod wt;
mod physics;
mod platform;
mod plugin_manifest;
mod plugin_sources;
mod process_source;
mod memprof;
mod profiler;
mod save;
mod sbom;
mod secrets;
mod save_slot;
mod slots;
mod sources;
#[cfg(test)]
mod sandbox_tests;
mod scenes;
mod screen_keyboard;
mod script;
mod testrun;
mod version;
mod vfxstrip;
mod view;
mod web_pkgs;
mod window_looks;
mod windowfx;
mod yaml_fns;
mod yaml_out;
mod ys;
mod ysc_backend;

/// Counts the heap in use, for the memory limit of game code (`gay_ys::mem`,
/// `game::set_memory_limit`).
#[global_allocator]
static GLOBAL: gay_ys_host::gay_ys::mem::Counting<mimalloc::MiMalloc> = gay_ys_host::gay_ys::mem::Counting(mimalloc::MiMalloc);

use anyhow::{bail, Context, Result};
use audio::Audio;
use game::Game;
pub(crate) use host_input::fill_input;
use input::Input;
use save::Saves;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

/// The logical size an input was made for: its `screen`, when it has one.
fn input_screen(input: &Value) -> Option<(u32, u32)> {
    let s = input.get("screen")?;
    let dim = |k: &str| s.get(k).and_then(Value::as_u64).filter(|&n| n > 0).map(|n| n as u32);
    Some((dim("width")?, dim("height")?))
}

//----------------------------------------------------------------- effects

/// The `content-scale` effect's zoom: a number from 0.5 to 4 (1 is the
/// display's own size).
pub fn content_scale(v: &Value) -> Result<f64, String> {
    match v.as_f64() {
        Some(k) if (0.5..=4.0).contains(&k) => Ok(k),
        _ => Err(format!("content-scale wants a number from 0.5 to 4, not {v}")),
    }
}

/// The pictures that came back for `"as" "image"` http requests go to the
/// renderer as the input that answers them is handed to the game, and an
/// answer naming one the renderer lacks (a replay, `shot`, `movie`: nothing
/// is fetched) gets a stand-in of its size.
///
/// Asset packs (`"as" "pack"`) are mounted the same way: the ones that came
/// back, and for a replay the kept copy each answer names
/// (src/runtime_packs.rs).
fn answer_images(game: &mut Game, gpu: Option<&mut gpu::Gpu>, input: &Value) {
    let packs = std::mem::take(&mut game.http.packs);
    if !packs.is_empty() || input.get("http").is_some() {
        runtime_packs::answer_packs(&game.dir, packs, input);
    }
    let images = std::mem::take(&mut game.http.images);
    if let Some(g) = gpu {
        for (name, img) in images {
            g.add_image(&name, img.0);
        }
        g.image_placeholders(input.get("http"));
    }
}

/// Perform effects returned by update. Returns false if the game asked to
/// quit. Only a `live` window (not a replay) opens an `open` effect's
/// address; without a clipboard (shot, replays) `copy` does nothing; without a
/// window the cursor stays as it is; without gamepads (shot, a hosted game,
/// no gamepad support) a rumble is printed. `mesh-make`, `mesh-free` and
/// `image-drop` go to the renderer, when there is one.
fn apply_effects(
    gpu: Option<&mut gpu::Gpu>,
    fx: &[Value],
    window: Option<&Window>,
    audio: &mut Audio,
    clip: Option<&mut clipboard::Clipboard>,
    pads: Option<&mut gamepad::Gamepads>,
    cursors: Option<&mut windowfx::Cursors>,
    live: bool,
) -> bool {
    let (mut clip, mut pads, mut cursors, mut gpu) = (clip, pads, cursors, gpu);
    let mut keep = true;
    for e in fx {
        if e.get("sound").is_some_and(Value::is_string) {
            audio.sound(e);
        } else if e.get("sound-make").is_some() {
            audio.make(e);
        } else if e.get("sound-stop").is_some() {
            audio.stop(e);
        } else if e.get("music").is_some() {
            audio.music(e);
        } else if audio::is_volume_effect(e) {
            audio.volume(e);
        } else if audio::is_listener_effect(e) {
            audio.listener(e);
        } else if let Some(m) = e.get("log") {
            println!("[log] {}", m.as_str().map(str::to_string).unwrap_or_else(|| m.to_string()));
        } else if e.get("mesh-make").is_some() || e.get("mesh-free").is_some() {
            if let Some(g) = gpu.as_deref_mut() {
                g.mesh_effect(e);
            }
        } else if let Some(n) = e.get("image-drop") {
            match (n.as_str(), gpu.as_deref_mut()) {
                (Some(name), Some(g)) => g.drop_image(name),
                (None, _) => eprintln!("image-drop wants a name, not {n}"),
                _ => {}
            }
        } else if let Some(v) = e.get("font-fallback") {
            if let Some(g) = gpu.as_deref_mut() {
                sysfont::apply(g, v);
            }
        } else if let Some(t) = e.get("title").and_then(Value::as_str) {
            if let Some(w) = window {
                w.set_title(t);
            }
        } else if e.get("window-drag").is_some() {
            // Only while a mouse button is held: the window then follows
            // the mouse until it is let go (a window with no title bar).
            if let (Some(w), true) = (window, live)
                && let Err(err) = w.drag_window()
            {
                eprintln!("window-drag: {err}");
            }
        } else if let Some(f) = e.get("fullscreen") {
            if let Some(w) = window {
                let on = match f {
                    Value::Bool(b) => *b,
                    _ => w.fullscreen().is_none(), // "toggle" (or anything else)
                };
                set_fullscreen(w, on);
            }
        } else if let Some(t) = e.get("copy") {
            if let Some(c) = clip.as_deref_mut() {
                c.copy(t.as_str().map(str::to_string).unwrap_or_else(|| t.to_string()).as_str());
            }
        } else if let Some(u) = e.get("open") {
            match opener::url(u) {
                Ok(u) if sandbox::denies("open") => println!("[open] {u} (not opened: a sandboxed game, without --allow open)"),
                Ok(u) if live => opener::open(u),
                Ok(u) => println!("[open] {u} (not opened: not a live window)"),
                Err(m) => eprintln!("{m}"),
            }
        } else if let Some(v) = e.get("screen-keyboard") {
            if live {
                screen_keyboard::apply(v);
            }
        } else if let Some(c) = e.get("cursor") {
            match windowfx::parse_cursor(c) {
                Ok(c) => {
                    if let (Some(w), Some(cur)) = (window, cursors.as_deref_mut()) {
                        cur.set(w, c);
                    }
                }
                Err(m) => eprintln!("{m}"),
            }
        } else if let Some(r) = gamepad::Rumble::parse(e) {
            match r {
                Ok(r) => {
                    if !pads.as_deref_mut().is_some_and(|p| p.rumble(&r)) {
                        println!("{}", r.log_line());
                    }
                }
                Err(m) => eprintln!("{m}"),
            }
        } else if e.get("save").is_some()
            || e.get("_save").is_some()
            || e.get("lobby").is_some()
            || e.get("pack-forget").is_some()
            || e.get("launch").is_some()
            || e.get("ask-close").is_some()
            || e.get("ime").is_some()
            || e.get("content-scale").is_some()
            || e.get("update-again").is_some()
            || e.get("wake-in").is_some()
            || e.get("window").is_some()
            || e.get("window-close").is_some()
            || host::Hosts::is_effect(e)
        {
            // Game::update handles saves, App::finish_tick the lobby,
            // launch, pack-forget, ask-close, content-scale, update-again and wake-in (schedule)
            // and windows (src/desk.rs), and host_after the hosted games.
        } else if e.get("quit").is_some() {
            keep = false;
        } else {
            eprintln!("unknown effect: {e}");
        }
    }
    keep
}

/// Answer the game's fs requests as input.fs, reading canvases back from
/// the renderer for a `write` or `save-as` of one (#688).
pub(crate) fn answer_fs(game: &mut Game, gpu: Option<&mut gpu::Gpu>, input: &mut Value) {
    match gpu {
        Some(g) => game.answer_fs_with(input, &mut |name| g.canvas_png(name)),
        None => game.answer_fs(input),
    }
}

/// Answer the last update's `pick` effects (see draw::pick_view) as
/// input.picks, against the view as drawn at `logical` size. An input that
/// already has picks (a replay) keeps them. Online games (and their
/// replays) get no picks: each machine's view and mouse differ, so an answer
/// in the shared input would desync the players.
fn answer_picks(game: &Game, gpu: Option<&mut gpu::Gpu>, logical: (u32, u32), input: &mut Value, hosts: &mut host::Hosts) {
    if game.picks.is_empty() || !game.net.is_null() || input.get("picks").is_some() || !input.is_object() {
        return;
    }
    input["picks"] = match gpu {
        Some(g) => {
            // A question about a particle system (host-particles) needs the
            // systems as they are now, hosted games' too, even before the
            // first frame drew them.
            if game.picks.iter().any(draw::is_particle_ask) {
                g.set_particles(&hosts.particles(&game.particles));
            }
            g.pick(game.view.nodes(), logical, &game.picks)
        }
        None if game.picks.iter().any(draw::is_particle_ask) => {
            let mut lib = gay_particles::Library::new();
            lib.set(&hosts.particles(&game.particles));
            draw::pick_view_with(&mut draw::ParticlesOnly(lib), game.view.nodes(), 1.0, logical, &game.picks, hosts.views())
        }
        None if game.picks.iter().any(draw::is_mesh_ask) => {
            draw::pick_view_with(&mut draw::MeshFiles::of_dir(&game.dir), game.view.nodes(), 1.0, logical, &game.picks, hosts.views())
        }
        None => draw::pick_view_with(&mut draw::NoTextures, game.view.nodes(), 1.0, logical, &game.picks, hosts.views()),
    };
}

/// Before an update of a game that hosts games (src/host.rs): give the
/// renderer their views, put input.games in the input (a replayed input
/// keeps its own), and return where the view on screen shows each game.
fn host_before(hosts: &mut host::Hosts, game: &mut Game, gpu: Option<&mut gpu::Gpu>, input: &mut Value) -> Vec<draw::Placement> {
    // init's game effects (init has no input to answer them in before now).
    if !game.init_games.is_empty() && game.net.is_null() {
        for e in std::mem::take(&mut game.init_games) {
            hosts.effect(&e);
        }
    }
    if !hosts.used {
        return Vec::new();
    }
    if let Some(g) = gpu {
        hosts.sync(g);
    }
    let status = hosts.status();
    if input.is_object() && input.get("games").is_none() {
        input["games"] = status;
    }
    draw::viewports(game.view.nodes(), hosts.views())
}

/// After it: carry out its `game` effects, then advance the playing games
/// by its dt, with their share of its input.
fn host_after(hosts: &mut host::Hosts, game: &Game, gpu: Option<&mut gpu::Gpu>, input: &Value, fx: &[Value], places: &[draw::Placement]) {
    let mut fx = fx.iter().filter(|e| host::Hosts::is_effect(e)).peekable();
    if fx.peek().is_some() && !game.net.is_null() {
        // Each machine would start its own processes; not in lockstep.
        eprintln!("[host] online games can't host games");
        return;
    }
    for e in fx {
        hosts.effect(e);
    }
    if !hosts.used {
        return;
    }
    let dt = input.get("dt").and_then(Value::as_f64).unwrap_or(0.0);
    match gpu {
        Some(g) => {
            hosts.sync(g);
            hosts.advance(input, dt, places, &mut |id, picks| g.pick_hosted(id, picks));
        }
        None => {
            let views = hosts.views().clone();
            hosts.advance(input, dt, places, &mut |id, picks| match views.get(id) {
                Some(v) => draw::pick_hosted(&mut draw::NoTextures, v, id, 1.0, picks),
                None => json!({}),
            });
        }
    }
}

fn set_fullscreen(w: &Window, on: bool) {
    w.set_fullscreen(on.then_some(winit::window::Fullscreen::Borderless(None)));
}

//------------------------------------------------------------------ online

/// An online game in progress (`run --net`).
struct NetPlay {
    client: net::Client,
    sync: Sync,
    /// Why the game cannot go on (a player left, the relay went away).
    gone: Option<String>,
    /// When the game started waiting for someone's input, to say so.
    stalled: Option<Instant>,
    /// State hashes, ours and the others', compared as they meet.
    check: net::DesyncCheck,
    /// Our state hashes waiting to go out together.
    hashes: net::HashBatch,
    /// What to say once the check found a mismatch.
    desync: Option<String>,
    /// The room, when the game came here from the lobby (it goes back
    /// there when the game ends).
    room: Option<String>,
    /// When `gone` was set.
    gone_at: Option<Instant>,
    /// The room's URL and the game's title, to come back after a drop.
    url: String,
    title: String,
    /// Our seat's rejoin secret (None from a relay that has no rejoining).
    secret: Option<String>,
    /// Where the secret is kept on disk (`--net` games), so starting the
    /// engine again with the same URL takes the seat back.
    secrets: Option<net::Secrets>,
    /// Our recent inputs, to send again over a new connection whatever the
    /// old one lost.
    sent: VecDeque<(u64, Value)>,
    /// After rejoining: the first tick of ours the relay did not have.
    /// Until our input is due for it, the game replays the relay's log
    /// as fast as it can, without sound.
    catch_up: u64,
    /// Players the relay says dropped out, and since when.
    away: std::collections::BTreeMap<usize, Instant>,
    /// While we are getting our own seat back over a new connection: since
    /// when, and when to try again.
    reconnect: Option<(Instant, Instant)>,
    /// After rejoining, the desync check confirmed we match the others.
    confirmed: bool,
    /// GAY_NET_SYNC_LOG=1: print each tick whose state hash matched the
    /// others' (scripts/net-physics.sh reads it); the last one printed.
    sync_log: Option<Option<u64>>,
    /// The room has open seats (#485): players come and go while it plays.
    open: bool,
    /// We only watch (`run --net URL --watch`): no seat, no input, nothing
    /// sent, and the game runs only ticks every player's input is in for.
    watching: bool,
}

impl Drop for NetPlay {
    /// Quitting an open room's game is leaving it: the relay frees the seat
    /// at once, and the others play on without waiting for us to come
    /// back. (In a room with fixed seats the seat is held, so a closed
    /// window or tab can come back to the match.)
    fn drop(&mut self) {
        if self.open && self.gone.is_none() && !self.watching {
            // The engine may be about to exit: see the message out.
            let client = std::mem::replace(&mut self.client, net::Client::gone());
            client.finish(json!({"type": "leave"}), Duration::from_millis(500));
        }
    }
}

/// How the machines keep in step: lockstep, or rollback for a game that
/// says `netcode: rollback` (src/rollplay.rs).
enum Sync {
    Lock(net::Lockstep),
    Roll(Box<rollplay::RollPlay>),
}

impl Sync {
    fn me(&self) -> usize {
        match self {
            Sync::Lock(l) => l.me,
            Sync::Roll(r) => r.r.me,
        }
    }
    fn players(&self) -> usize {
        match self {
            Sync::Lock(l) => l.players,
            Sync::Roll(r) => r.r.players,
        }
    }
    fn delay(&self) -> u64 {
        match self {
            Sync::Lock(l) => l.delay,
            Sync::Roll(r) => r.r.delay,
        }
    }
    /// The next tick to run (for the first time).
    fn next(&self) -> u64 {
        match self {
            Sync::Lock(l) => l.next,
            Sync::Roll(r) => r.r.next,
        }
    }
    fn receive(&mut self, player: usize, tick: u64, input: Value) {
        match self {
            Sync::Lock(l) => l.receive(player, tick, input),
            Sync::Roll(r) => r.receive(player, tick, input),
        }
    }
    /// A `joined` or `left` from the relay (an open room).
    fn change(&mut self, msg: &Value) -> Result<(), String> {
        match self {
            Sync::Lock(l) => l.change(msg),
            Sync::Roll(r) => r.r.change(msg),
        }
    }
    /// The seats as the room's `start` says (open rooms: see net::Roster).
    fn seat(&mut self, start: &Value) {
        match self {
            Sync::Lock(l) => l.seat(start),
            Sync::Roll(r) => r.r.seat(start),
        }
    }
    fn waiting_for(&self) -> Vec<usize> {
        match self {
            Sync::Lock(l) => l.waiting_for(),
            Sync::Roll(r) => r.r.waiting_for(),
        }
    }
    /// The next tick can run on real inputs only (after a player left, or
    /// while catching up, nothing runs on a guess).
    fn ready(&self) -> bool {
        match self {
            Sync::Lock(l) => l.ready(),
            Sync::Roll(r) => r.r.next < r.r.confirmed(),
        }
    }
    fn rollback(&self) -> bool {
        matches!(self, Sync::Roll(_))
    }
    /// The first tick whose inputs we still need from the relay's log after
    /// a drop: rollback has run past ticks it lacks others' inputs for, so
    /// it asks from its confirmed frontier, not `next` (as web/engine.js).
    fn rejoin_from(&self) -> u64 {
        match self {
            Sync::Lock(l) => l.next,
            Sync::Roll(r) => r.r.confirmed(),
        }
    }
}

/// The rollback window of a game whose `config()` says `netcode: rollback`
/// and that can play that way (ysc, real time: plan D2); None for
/// lockstep. `say`: tell the player when the game asks for rollback but
/// plays lockstep.
fn wanted_rollback(game: &Game, say: bool) -> Option<u64> {
    if !game.config.rollback {
        return None;
    }
    let why = if game.config.tick_rate == 0 {
        "a turn-based game has nothing to predict"
    } else {
        return Some(game.config.rollback_window.unwrap_or(net::ROLLBACK_WINDOW));
    };
    if say {
        println!("[net] netcode: rollback, but {why}: playing lockstep");
    }
    None
}

/// How the room plays: what the game wants, if the room's `start` agrees.
/// A relay from before rollback says nothing, so every player there plays
/// lockstep.
fn rollback_mode(game: &Game, start: &Value) -> Option<u64> {
    match (wanted_rollback(game, false), net::starts_rollback(start)) {
        (Some(w), true) => Some(w),
        (Some(_), false) => {
            println!("[net] the relay does not know rollback: playing lockstep");
            None
        }
        (None, true) => {
            eprintln!("[net] the room plays by rollback, which this game can't here: playing lockstep (expect a desync)");
            None
        }
        (None, false) => None,
    }
}

/// How many of our own inputs to keep for sending again (10 s at 60 ticks/s).
const SENT_KEPT: usize = 600;
/// How long to keep trying to get back to the relay after a drop.
const RECONNECT_FOR: Duration = Duration::from_secs(60);

/// The shortest gap between two `update-again` updates in a row (#477): a
/// game that asks every time runs about 60 a second, not as fast as it can.
const AGAIN_EVERY: Duration = Duration::from_millis(16);
/// The longest `wake-in`, in seconds (a day).
const MAX_WAKE_IN: f64 = 86_400.0;
/// How often an idle turn-based game's loop looks at pads, reloads, files
/// and http answers. It draws nothing unless something changed (#471).
const IDLE_POLL: Duration = Duration::from_millis(16);

impl NetPlay {
    /// `rollback`: the window of a game that plays by rollback, when the
    /// room's `start` agrees (`rollback_mode`); None for lockstep.
    fn new(j: net::Joined, url: String, title: String, room: Option<String>, secrets: Option<net::Secrets>, rollback: Option<u64>) -> NetPlay {
        let players = j.start.get("players").and_then(Value::as_u64).unwrap_or(2) as usize;
        let delay = j.start.get("delay").and_then(Value::as_u64).unwrap_or(net::DEFAULT_DELAY);
        let neutral = net::player_input(Input::default().to_json(0.0, 0));
        let secret = j.secret();
        if let (Some(s), Some(store)) = (&secret, &secrets) {
            store.keep(j.me, s);
        }
        let mut sync = match rollback {
            Some(window) => Sync::Roll(Box::new(rollplay::RollPlay::new(net::Rollback::new(j.me, players, delay, window, &neutral)))),
            None => Sync::Lock(net::Lockstep::new(j.me, players, delay, &neutral)),
        };
        sync.seat(&j.start);
        NetPlay {
            open: j.start.get("seats").and_then(Value::as_str) == Some("open"),
            watching: j.watching(),
            sync,
            gone: None,
            stalled: None,
            check: net::DesyncCheck::default(),
            hashes: net::HashBatch::default(),
            desync: None,
            room,
            gone_at: None,
            url,
            title,
            secret,
            secrets,
            sent: VecDeque::new(),
            catch_up: j.resume().unwrap_or(0),
            away: Default::default(),
            reconnect: None,
            confirmed: false,
            sync_log: std::env::var_os("GAY_NET_SYNC_LOG").map(|_| None),
            client: j.client,
        }
    }

    /// Replaying the relay's log after rejoining: our next input is one
    /// the log already had.
    fn catching_up(&self) -> bool {
        self.sync.next() + self.sync.delay() < self.catch_up
    }

    /// The game cannot go on: say why, and forget our seat.
    fn end(&mut self, why: String) {
        if self.gone.is_none() {
            if let Some(s) = &self.secrets {
                s.forget(self.sync.me());
            }
            self.gone = Some(why);
        }
    }

    /// Get our seat back over a new connection (the old one dropped); a
    /// spectator asks for the log from where they are.
    fn reconnect(&mut self) {
        let hello = match &self.secret {
            _ if self.watching => net::watch_hello(&self.url, &self.title, self.sync.rejoin_from(), self.sync.rollback(), &Default::default()),
            Some(secret) => net::rejoin_hello(&self.url, &self.title, secret, self.sync.rejoin_from(), self.sync.rollback()),
            None => return,
        };
        let now = Instant::now();
        let since = self.reconnect.map_or(now, |r| r.0);
        if now - since > RECONNECT_FOR {
            self.end("lost the relay".into());
            return;
        }
        if since == now {
            println!("[net] lost the relay; reconnecting");
        }
        self.reconnect = Some((since, now + Duration::from_secs(1)));
        self.client = net::Client::open(&self.url);
        self.client.send(hello);
    }

    /// Back in our seat over the new connection: send again the inputs the
    /// relay never got.
    fn reconnected(&mut self, welcome: &Value) {
        let resume = welcome.get("resume").and_then(Value::as_u64).unwrap_or(0);
        if let Some((since, _)) = self.reconnect.take() {
            println!("[net] back in the room after {:.1} s", since.elapsed().as_secs_f64());
        }
        for (tick, input) in self.sent.iter().filter(|(t, _)| *t >= resume) {
            self.client.send(json!({"type": "input", "tick": tick, "input": input}));
        }
    }

    /// Send the desync check's hashes or state (a spectator keeps them).
    fn send_check(&self, msg: Value) {
        if self.reconnect.is_none() && !self.watching {
            self.client.send(msg);
        }
    }

    /// Send our input for a tick (kept, in case the connection drops).
    fn send_input(&mut self, tick: u64, input: Value) {
        if self.reconnect.is_none() {
            self.client.send(json!({"type": "input", "tick": tick, "input": input}));
        }
        self.sent.push_back((tick, input));
        if self.sent.len() > SENT_KEPT {
            self.sent.pop_front();
        }
    }

    /// What to show over the game, if anything.
    fn problem(&self) -> Option<String> {
        if let Some(g) = &self.gone {
            return Some(format!("[net] {g}"));
        }
        if let Some(d) = &self.desync {
            return Some(format!("[net] {d}"));
        }
        if let Some((since, _)) = self.reconnect {
            return Some(format!("[net] lost the relay; reconnecting ({:.0} s)", since.elapsed().as_secs_f64()));
        }
        if self.catching_up() {
            return Some(format!("[net] catching up: tick {} of {}", self.sync.next(), self.catch_up));
        }
        let waiting = self.stalled.filter(|t| t.elapsed() > Duration::from_millis(500))?;
        let who = self.sync.waiting_for();
        if let Some(t) = who.iter().filter_map(|p| self.away.get(p)).min() {
            let names: Vec<String> = who.iter().filter(|p| self.away.contains_key(p)).map(|p| (p + 1).to_string()).collect();
            return Some(format!(
                "[net] waiting for player {} to come back ({:.0} s)",
                names.join(", "),
                t.elapsed().as_secs_f64()
            ));
        }
        let who: Vec<String> = who.iter().map(|p| (p + 1).to_string()).collect();
        Some(format!("[net] waiting for player {} ({:.0} s)", who.join(", "), waiting.elapsed().as_secs_f64()))
    }
}

/// Where a desync dump goes: `desync-tick120-player1.json` in the current
/// directory.
fn desync_file(tick: u64, player: usize) -> String {
    format!("desync-tick{tick}-player{}.json", player + 1)
}

/// The hashes disagree: say so, save our state as it was at that tick, and
/// send it to the others so they can save it and show where the two differ.
fn desync_found(np: &mut NetPlay, game: &Game, d: net::Desync) {
    let me = np.sync.me();
    let state = game.hashed_state(d.tick);
    let file = desync_file(d.tick, me);
    let saved = std::fs::write(&file, serde_json::to_string_pretty(&state).unwrap_or_default());
    eprintln!("[net] {d}: hash {} here, {} there", d.mine, d.theirs);
    match saved {
        Ok(()) => eprintln!("[net] this machine's state at tick {} is in {file}", d.tick),
        Err(e) => eprintln!("[net] could not save {file}: {e}"),
    }
    np.desync = Some(format!("{d}; states saved as desync-tick{}-player*.json", d.tick));
    // Our hashes still waiting go first, so the others find it too.
    if let Some(msg) = np.hashes.flush() {
        np.send_check(msg);
    }
    let msg = json!({"type": "state", "tick": d.tick, "state": state});
    if net::encode(&msg).len() <= net::MAX_STATE_BYTES {
        np.send_check(msg);
    } else if !np.watching {
        eprintln!("[net] the state is too big to send to the other players");
    }
}

/// Another player's state, sent when the hashes disagreed: save it next to
/// ours and print where they differ.
fn their_state(game: &Game, player: usize, tick: u64, theirs: &Value) {
    let file = desync_file(tick, player);
    if let Err(e) = std::fs::write(&file, serde_json::to_string_pretty(theirs).unwrap_or_default()) {
        eprintln!("[net] could not save {file}: {e}");
        return;
    }
    eprintln!("[net] player {}'s state at tick {tick} is in {file}", player + 1);
    let mine = game.hashed_state(tick);
    if mine.is_null() {
        return;
    }
    let diff = net::state_diff(&mine, theirs, 10);
    if diff.is_empty() {
        eprintln!("[net] the states look the same in JSON: they differ in number types (2 here, 2.0 there) or in something JSON cannot show");
    }
    for line in diff {
        eprintln!("[net]   {line} (here vs player {})", player + 1);
    }
}

//------------------------------------------------------------------ window

struct Win {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    gpu: gpu::Gpu,
    /// How the window looks now (config `decorations` and the rest).
    looks: windowfx::Looks,
    /// The adapter the GPU came from (extra windows' surfaces ask it).
    adapter: wgpu::Adapter,
}

struct App {
    game: Game,
    instance: wgpu::Instance,
    win: Option<Win>,
    /// The game's other windows (multi-window games, src/desk.rs).
    desk: desk::Desk,
    input: Input,
    gamepads: gamepad::Gamepads,
    /// The cursor the game asked for (`cursor` effects).
    cursors: windowfx::Cursors,
    last: Instant,
    acc: f64,
    /// The picture may have changed since the last frame drawn (an update,
    /// a reload, a window event): `about_to_wait` asks for a frame only
    /// then (#471, #492).
    dirty: bool,
    /// A turn-based game asked for one more update (`update-again`, #477).
    again: bool,
    /// When the last `update-again` update ran, so a game that asks every
    /// time still runs at most about 60 of them a second.
    again_last: Option<Instant>,
    /// When a turn-based game asked to update again (`wake-in`, #492).
    wake_at: Option<Instant>,
    last_reload_check: Instant,
    record: Option<std::fs::File>,
    replay: Option<VecDeque<Value>>,
    reported_error: Option<String>,
    dev: devtools::Devtools,
    audio: Audio,
    /// For a resizable game: the logical size of the last update's input,
    /// so the frame matches the state (replays keep the recorded size).
    screen: Option<(u32, u32)>,
    /// `fullscreen` from config, to notice it changing on reload.
    cfg_fullscreen: bool,
    /// Online play, when the game was started with `--net` or joined a
    /// room from the lobby.
    net: Option<NetPlay>,
    /// The relay's lobby (`--relay`, or `relay` in config).
    lobby: Option<net::Lobby>,
    /// The player's own save slots, put aside while online.
    offline_saves: Option<Saves>,
    /// The last input.lobby, so a turn-based game updates when it changes.
    last_lobby: Value,
    /// The tick being run replays the past (catching up after rejoining).
    quiet: bool,
    /// For the `copy` effect and Ctrl+V / Cmd+V (input.paste).
    clipboard: clipboard::Clipboard,
    /// Modifier keys held, for Ctrl+V / Cmd+V.
    mods: winit::keyboard::ModifiersState,
    /// The game asked to be asked before the window closes (an `ask-close`
    /// effect, for unsaved work): closing the window sends input.close.
    ask_close: bool,
    /// The window was asked to close: the next update gets input.close.
    close_asked: bool,
    /// The window is closing (close requested, or the game's `quit` effect):
    /// the event loop exits and the surface is left alone.
    closing: bool,
    /// A resizable game's zoom (the `content-scale` effect): its logical
    /// size is the window over the display's scale factor times this.
    content_scale: f64,
    /// The games this game hosts (`game` effects, `viewport` commands).
    hosts: host::Hosts,
    /// The game packages this game launched (`launch` effects, src/launch.rs).
    launches: launch::Launches,
    /// Draw problems already printed: each is printed once, not every frame.
    reported_draw: std::collections::HashSet<String>,
    /// A bundled game (started with no arguments): a YS error gets a
    /// screen for players and a crash log (src/crash.rs).
    bundled: bool,
    /// That screen, for the error being shown.
    player_error: Option<String>,
    /// The engine panicked: the crash screen's text. The game no longer runs.
    crashed: Option<String>,
    /// An error that stopped the engine inside the event loop (no window,
    /// no GPU); `run_window` returns it.
    fatal: Option<anyhow::Error>,
    /// `GAY_ENGINE_CRASH_TEST`: panic at this tick, to try the crash screen.
    crash_test: Option<u64>,
    /// Frames of the crash screen still to draw: a few, not one, since a
    /// frame can fail to show (no texture, or a driver that shows frames
    /// late); after them it is drawn when the window asks.
    crash_frames: u8,
    /// `--vfx-quality`, over the game's `vfx-quality` config.
    vfx_quality: Option<f64>,
}

impl App {
    /// The logical canvas size: the configured one, or for a resizable game
    /// the size the last update saw.
    fn logical(&self) -> (u32, u32) {
        match self.screen {
            Some(s) if self.game.config.resizable => s,
            _ => (self.game.config.width, self.game.config.height),
        }
    }

    /// A window position (physical pixels) in logical canvas coordinates,
    /// for the mouse and touches.
    fn to_canvas(&self, p: winit::dpi::PhysicalPosition<f64>) -> Option<(f32, f32)> {
        let w = self.win.as_ref()?;
        let logical = self.logical();
        let size = (w.surface_config.width, w.surface_config.height);
        let [vx, vy, vw, vh] = gpu::viewport(size, logical, self.game.config.scale);
        Some(((p.x as f32 - vx) / vw * logical.0 as f32, (p.y as f32 - vy) / vh * logical.1 as f32))
    }

    /// The `ime` effect: allow the IME while a text widget has the focus,
    /// with its candidate window by the caret (canvas pixels to the window's).
    fn apply_ime(&mut self, v: &Value) {
        let Some(w) = &self.win else { return };
        match windowfx::parse_ime(v) {
            Ok(None) => w.window.set_ime_allowed(false),
            Ok(Some([x, y, cw, ch])) => {
                let logical = self.logical();
                let size = (w.surface_config.width, w.surface_config.height);
                let [vx, vy, vw, vh] = gpu::viewport(size, logical, self.game.config.scale);
                let (kx, ky) = (f64::from(vw) / logical.0 as f64, f64::from(vh) / logical.1 as f64);
                w.window.set_ime_allowed(true);
                w.window.set_ime_cursor_area(
                    winit::dpi::PhysicalPosition::new(f64::from(vx) + x * kx, f64::from(vy) + y * ky),
                    winit::dpi::PhysicalSize::new((cw * kx).max(1.0), (ch * ky).max(1.0)),
                );
            }
            Err(m) => eprintln!("{m}"),
        }
    }

    /// Recompute the window's logical size (resizable games), so the next
    /// update sees it.
    fn update_screen(&mut self) {
        let Some(w) = &self.win else { return };
        let cfg = &self.game.config;
        let screen = cfg.resizable.then(|| {
            let size = (w.surface_config.width, w.surface_config.height);
            gpu::resized_logical(size, (cfg.width, cfg.height), cfg.scale, w.window.scale_factor() * self.content_scale)
        });
        if screen != self.input.screen {
            self.input.screen = screen;
            self.input.resized = screen.is_some();
        }
    }

    fn tick_once(&mut self, mut input: Value) {
        // The game quit earlier in this step (a catch-up loop): no more updates.
        if self.closing {
            return;
        }
        let logical = self.logical();
        let places = host_before(&mut self.hosts, &mut self.game, self.win.as_mut().map(|w| &mut w.gpu), &mut input);
        answer_picks(&self.game, self.win.as_mut().map(|w| &mut w.gpu), logical, &mut input, &mut self.hosts);
        answer_fs(&mut self.game, self.win.as_mut().map(|w| &mut w.gpu), &mut input);
        self.game.answer_load(&mut input);
        self.game.answer_http(&mut input);
        answer_images(&mut self.game, self.win.as_mut().map(|w| &mut w.gpu), &input);
        self.game.answer_sources(&mut input);
        self.game.answer_notify(&mut input);
        self.launches.poll();
        self.launches.answer(&mut input);
        let written = std::mem::take(&mut self.game.assets_written);
        if let Some(w) = self.win.as_mut().filter(|_| !written.is_empty()) {
            w.gpu.invalidate_assets(&written);
        }
        if let Some(f) = &mut self.record {
            let _ = writeln!(f, "{input}");
        }
        if let Some(s) = input_screen(&input) {
            self.screen = Some(s);
        }
        let started = Instant::now();
        let tick = self.game.tick;
        let fx = self.game.update(&input);
        host_after(&mut self.hosts, &self.game, self.win.as_mut().map(|w| &mut w.gpu), &input, &fx, &places);
        self.dev.timed_tick(started.elapsed(), self.game.ys_time, self.game.hist_time, self.game.tick);
        if self.game.tick != tick {
            self.dev_snapshot(Some(input));
        }
        self.finish_tick(fx);
    }

    /// `update-again` and `wake-in` effects (#477, #492): one more update
    /// of a turn-based game straight away, or after some seconds. Only for
    /// a live, offline, turn-based game: one that ticks updates anyway, a
    /// replay plays its recorded inputs, and online games run in turns.
    fn schedule(&mut self, fx: &[Value]) {
        if self.game.config.tick_rate != 0 || self.net.is_some() || self.replay.is_some() {
            return;
        }
        for e in fx {
            if e.get("update-again").is_some_and(|v| v.as_bool() != Some(false)) {
                self.again = true;
            }
            match e.get("wake-in") {
                None => {}
                Some(v) => match v.as_f64() {
                    Some(secs) if secs.is_finite() && secs >= 0.0 => {
                        self.wake_at = Some(Instant::now() + Duration::from_secs_f64(secs.min(MAX_WAKE_IN)));
                    }
                    _ if v.is_null() || v.as_bool() == Some(false) => self.wake_at = None,
                    _ => eprintln!("wake-in wants seconds (0 or more), or null to cancel, not {v}"),
                },
            }
        }
    }

    fn finish_tick(&mut self, fx: Vec<Value>) {
        self.dirty = true;
        self.schedule(&fx);
        if let Some(c) = fx.iter().rev().find_map(|e| e.get("content-scale")) {
            match content_scale(c) {
                Ok(k) if k != self.content_scale => {
                    self.content_scale = k;
                    self.update_screen();
                }
                Ok(_) => {}
                Err(m) => eprintln!("{m}"),
            }
        }
        if let Some(v) = fx.iter().rev().find_map(|e| e.get("ime")) {
            self.apply_ime(v);
        }
        self.desk.queue(&fx);
        // A window-drag of another window: the one it names, or the one
        // under the mouse (`true`).
        let fx: Vec<Value> = fx
            .into_iter()
            .filter(|e| {
                let Some(d) = e.get("window-drag") else { return true };
                let id = d.as_str().map(str::to_string).or_else(|| self.desk.mouse_in.clone());
                match id.as_deref().and_then(|i| self.desk.extras.get(i)) {
                    Some(x) => {
                        if self.replay.is_none() && let Err(err) = x.window.drag_window() {
                            eprintln!("window-drag: {err}");
                        }
                        false
                    }
                    None => true,
                }
            })
            .collect();
        let (window, gpu) = match self.win.as_mut() {
            Some(w) => (Some(w.window.as_ref()), Some(&mut w.gpu)),
            None => (None, None),
        };
        // A game catching up after rejoining plays no one-shot sounds (or
        // rumbles) from the past; voices (an id, or a loop) still start, stop and change.
        let fx: Vec<Value> =
            if self.quiet { fx.into_iter().filter(|e| !audio::is_one_shot(e) && e.get("rumble").is_none()).collect() } else { fx };
        self.audio.game_started(self.game.starts);
        // Sounds with `at` are timed from the nominal time of the tick that made them.
        let rate = self.game.config.tick_rate;
        self.audio.set_tick((rate > 0).then(|| self.game.tick as f64 / f64::from(rate)));
        // A replay leaves the clipboard alone, and opens no addresses.
        let live = self.replay.is_none();
        let clip = if live { Some(&mut self.clipboard) } else { None };
        if let Some(a) = fx.iter().rev().find_map(|e| e.get("ask-close")) {
            self.ask_close = a.as_bool().unwrap_or(false);
        }
        // A replay doesn't hold the viewer's mouse: its input comes from the file.
        let fx: Vec<Value> = if self.replay.is_some() {
            fx.into_iter().map(|e| if e.get("cursor").and_then(Value::as_str) == Some("lock") { json!({"cursor": "none"}) } else { e }).collect()
        } else {
            fx
        };
        if !apply_effects(gpu, &fx, window, &mut self.audio, clip, Some(&mut self.gamepads), Some(&mut self.cursors), live) {
            // Leave through the event loop, so the end-of-run output (the
            // --profile table) is printed by run_window.
            self.closing = true;
            return;
        }
        self.input.set_locked(self.cursors.locked());
        // Replays only show what the lobby did.
        if self.replay.is_none() {
            for e in fx.iter().filter(|e| e.get("lobby").is_some()) {
                self.lobby_effect(e);
            }
            for e in fx.iter().filter(|e| e.get("launch").is_some()) {
                self.launches.effect(&self.game.dir, e, true, self.net.is_some());
            }
            for e in fx.iter().filter(|e| e.get("pack-forget").is_some()) {
                // Kept packs are the launcher's: a sandboxed game can't remove them.
                if sandbox::current().is_some_and(|a| !a.all) {
                    println!("[pack-forget] not done: a sandboxed game can't remove kept packs");
                } else if let Some(hash) = e["pack-forget"].as_str().filter(|h| self.launches.runs_from(h)) {
                    println!("[pack-forget] not done: {hash} runs a game this one launched; forget it once it ends");
                } else {
                    runtime_packs::forget(&self.game.dir, e);
                }
            }
        } else {
            for e in fx.iter().filter(|e| e.get("launch").is_some()) {
                self.launches.effect(&self.game.dir, e, false, false);
            }
        }
    }

    fn can_fast_tick(&mut self) -> bool {
        !self.game.http_waiting()
            && !self.game.sources_waiting()
            && !self.game.notify_waiting()
            && !self.launches.poll()
            && self.record.is_none()
            && self.net.is_none()
            && self.replay.is_none()
            && !self.hosts.used
            && self.game.init_games.is_empty()
            && self.game.picks.is_empty()
            && !self.game.has_fs_requests()
            && !self.game.has_load_requests()
            && self.lobby.is_none()
            && !self.game.has_scene_edit()
            && !self.close_asked
            && self.game.assets_written.is_empty()
    }

    fn tick_local(&mut self, dt: f64) {
        if self.closing {
            return;
        }
        self.input.music = self.audio.music_state(dt);
        if self.can_fast_tick() {
            if let Some((w, h)) = self.input.screen && w > 0 && h > 0 {
                self.screen = Some((w, h));
            }
            let started = Instant::now();
            let tick = self.game.tick;
            let fx = self.game.update_input(&self.input, dt);
            if fx.iter().any(|e| e.get("game").is_some()) {
                let inp = self.local_input(dt);
                self.input.clear_edges();
                host_after(&mut self.hosts, &self.game, self.win.as_mut().map(|w| &mut w.gpu), &inp, &fx, &[]);
            } else {
                self.input.clear_edges();
            }
            self.dev.timed_tick(started.elapsed(), self.game.ys_time, self.game.hist_time, self.game.tick);
            // The update kept its state for time travel (game.history).
            if self.game.tick != tick {
                self.dev_snapshot_updated();
            }
            self.finish_tick(fx);
        } else {
            let inp = self.local_input(dt);
            self.input.clear_edges();
            self.tick_once(inp);
        }
    }

    fn lobby_effect(&mut self, e: &Value) {
        let Some(lobby) = &mut self.lobby else {
            eprintln!("[lobby] this game has no relay: start it with --relay ws://HOST:PORT (or set relay in config)");
            return;
        };
        let leave = e.get("lobby").and_then(Value::as_str) == Some("leave");
        if let Some(np) = &self.net {
            // Online, every machine leaves together (they ran the same
            // update), or with `"player" p`, player p alone: the relay
            // frees their seat (an open room goes on without them).
            let who = e.get("player").and_then(Value::as_u64);
            if leave && who.is_none_or(|p| p as usize == np.sync.me()) && np.room.is_some() {
                if who.is_some() {
                    np.client.send(json!({"type": "leave"}));
                }
                self.back_to_lobby(None);
            }
            return;
        }
        lobby.effect(e);
    }

    /// Should closing the window go to the game as input.close rather than
    /// quit? Only when it asked (`ask-close`), runs offline and live, and
    /// can answer: a game stopped by an error, paused in the devtools, or
    /// already asked and not yet updated closes at once, so a broken game
    /// never keeps its window open.
    fn asks_before_close(&self) -> bool {
        self.ask_close
            && !self.close_asked
            && self.net.is_none()
            && self.replay.is_none()
            && !self.dev.paused
            && self.game.error.is_none()
            && !self.game.load_failed()
    }

    /// The local input for an offline update, with input.lobby in a lobby.
    fn local_input(&mut self, dt: f64) -> Value {
        let mut inp = self.input.to_json(dt, self.game.tick);
        if let Some(l) = &self.lobby {
            self.last_lobby = l.snapshot();
            inp["lobby"] = self.last_lobby.clone();
        }
        if let Some(edit) = self.game.take_scene_edit() {
            inp["scene-edit"] = edit;
        }
        if std::mem::take(&mut self.close_asked) {
            inp["close"] = Value::Bool(true);
        }
        inp
    }

    /// A room the lobby joined has started: restart the game online.
    fn go_online(&mut self, joined: net::Joined, room: String) {
        let Some(seed) = joined.start.get("seed").and_then(Value::as_u64) else {
            eprintln!("[net] start without a seed");
            return;
        };
        let url = match &self.lobby {
            Some(l) => net::room_url(&l.relay, &room),
            None => return,
        };
        if let Some(l) = &mut self.lobby {
            l.close();
            self.game.lobby = l.env(Some(&room));
        }
        // Init sees no slots online; saves still go to the player's own.
        let dir = self.offline_saves.get_or_insert_with(|| std::mem::take(&mut self.game.saves)).dir.clone();
        self.game.saves = Saves::online(dir);
        let players = joined.start.get("players").and_then(Value::as_u64).unwrap_or(2) as usize;
        let net_env = net::net_env(joined.me, players, &joined.start);
        // A spectator never guesses (see run --watch).
        let watching = joined.watching();
        let rollback = rollback_mode(&self.game, &joined.start).map(|w| if watching { 0 } else { w });
        let np = NetPlay::new(joined, url, self.game.config.title.clone(), Some(room.clone()), None, rollback);
        self.game.seed = seed;
        self.game.net = net_env;
        // Back in a match we left: init's settled effects (http) went out the first time.
        self.game.catching_up = np.catching_up();
        self.game.start();
        self.game.catching_up = false;
        if np.watching {
            println!("[net] watching room {room}: {} players; Escape goes back to the lobby", np.sync.players());
        } else {
            println!(
                "[net] room {room} started: player {} of {}, {} ticks of input delay",
                np.sync.me() + 1,
                np.sync.players(),
                np.sync.delay()
            );
        }
        self.net = Some(np);
        self.restarted();
    }

    /// Leave the online game and restart in the lobby, saying why.
    fn back_to_lobby(&mut self, notice: Option<String>) {
        self.net = None;
        self.dev.net = None;
        if let Some(s) = self.offline_saves.take() {
            let online = std::mem::replace(&mut self.game.saves, s);
            self.game.saves.back_from_online(online);
        }
        self.game.net = Value::Null;
        self.game.seed = time_seed();
        if let Some(l) = &mut self.lobby {
            l.notice = notice;
            self.game.lobby = l.env(None);
        }
        self.game.start();
        self.restarted();
    }

    /// After a restart: a new recording, if one is kept, and a fresh start
    /// for the input and the clock.
    fn restarted(&mut self) {
        if let Some(f) = &mut self.record {
            let mut head = json!({
                "format": version::RECORDING_FORMAT,
                "engine": version::VERSION,
                "runtime": self.game.runtime_version(),
                "seed": self.game.seed,
                "saves": self.game.saves.slots,
                "scenes": self.game.scenes.hash(),
                "packs": package::game_packs(&self.game.dir, &game::wanted_plugins(&platform::Native, &self.game.dir).0),
                "locales": game::player_locales(),
            });
            if !self.game.net.is_null() {
                head["net"] = self.game.net.clone();
            }
            let _ = f.set_len(0).and_then(|_| f.rewind()).and_then(|_| writeln!(f, "{head}"));
        }
        self.input.clear_edges();
        self.acc = 0.0;
        self.dev_snapshot(None);
    }

    fn step(&mut self) {
        if self.closing {
            return;
        }
        let now = Instant::now();
        let elapsed = (now - self.last).as_secs_f64().min(0.25);
        self.last = now;

        if self.game.poll_dialogs() {
            self.dirty = true;
        }
        if now - self.last_reload_check > Duration::from_millis(300) {
            self.last_reload_check = now;
            if self.game.poll_scenes() {
                self.dirty = true;
                println!("[reload] scenes");
            }
            self.game.poll_watches();
            if self.game.poll_reload() {
                self.dirty = true;
                println!("[reload] code");
                self.reported_draw.clear(); // report again after an edit
                self.audio.reload();
                self.cursors.reload();
                if let Some(w) = &mut self.win {
                    w.gpu.reload_assets();
                    w.window.set_title(&self.game.config.title);
                    w.window.set_window_icon(self.game.config.icon.as_ref().and_then(|n| windowfx::window_icon(&self.game.dir.join("assets"), n)));
                    if self.game.config.fullscreen != self.cfg_fullscreen {
                        set_fullscreen(&w.window, self.game.config.fullscreen);
                    }
                }
                self.cfg_fullscreen = self.game.config.fullscreen;
                self.update_screen();
            }
        }
        if self.game.error.is_some() {
            if self.game.error != self.reported_error {
                self.dirty = true;
                let e = self.game.error.as_deref().unwrap_or("");
                eprintln!("{e}");
                if self.bundled {
                    let log = crash::write("the game stopped with a YS error", e);
                    if let Some(p) = &log {
                        eprintln!("crash log: {}", p.display());
                    }
                    self.player_error = Some(crash::player_error_text(e, log.as_deref()));
                }
                self.reported_error = self.game.error.clone();
            }
            return;
        }
        self.reported_error = None;
        self.player_error = None;
        if self.crash_test.is_some_and(|t| self.game.tick >= t) {
            panic!("GAY_ENGINE_CRASH_TEST: a test panic at tick {}", self.game.tick);
        }
        self.gamepads.poll(&mut self.input.pads);
        if self.desk.used
            && let Some(w) = &self.win
        {
            self.input.desk_changed |= self.desk.changed;
            // Windows closed since an update last ran are kept for it.
            let unread = self.input.desk.as_mut().and_then(|d| d.remove("window-closed"));
            self.input.desk = self.desk.input(&w.window);
            if let (Some(Value::Array(mut was)), Some(d)) = (unread, self.input.desk.as_mut()) {
                if let Some(Value::Array(now)) = d.remove("window-closed") {
                    was.extend(now);
                }
                d.insert("window-closed".into(), Value::Array(was));
            }
            self.input.mouse_window = self.desk.mouse_in.clone();
        }
        if self.dev.paused {
            return;
        }

        if self.net.is_none()
            && let Some((joined, room)) = self.lobby.as_mut().and_then(net::Lobby::poll) {
            self.go_online(joined, room);
        }
        if self.net.is_some() {
            self.net_step(elapsed);
            return;
        }
        let rate = self.game.config.tick_rate;
        if self.replay.is_some() {
            // Replays feed recorded inputs at the game's own pace
            // (turn-based recordings advance about 4 turns per second).
            self.acc += elapsed;
            let per = if rate == 0 { 0.25 } else { 1.0 / rate as f64 };
            while self.acc >= per {
                self.acc -= per;
                let Some(inp) = self.replay.as_mut().and_then(|q| q.pop_front()) else { break };
                self.tick_once(inp);
            }
            return;
        }
        if rate == 0 {
            // Turn-based: one update per input event, and one to answer picks
            // and fs requests.
            let lobby_moved = self.lobby.as_ref().is_some_and(|l| l.snapshot() != self.last_lobby);
            let asked = !self.game.picks.is_empty()
                || self.game.has_fs_requests()
                || self.game.has_load_requests()
                || self.game.http_waiting()
                || self.game.sources_waiting()
                || self.game.notify_waiting()
                || self.launches.poll()
                || (self.hosts.used && self.hosts.answered());
            let woke = self.input.wakes(self.game.config.wake_mouse) || self.close_asked;
            // init's update-again and wake-in.
            if !self.game.init_wake.is_empty() {
                let w = std::mem::take(&mut self.game.init_wake);
                self.schedule(&w);
            }
            // update-again (at most about 60 a second in a row) and wake-in.
            let now = Instant::now();
            let again = self.again && self.again_last.is_none_or(|t| now - t >= AGAIN_EVERY);
            let timer = self.wake_at.is_some_and(|t| now >= t);
            if woke || lobby_moved || self.game.has_scene_edit() || asked || again || timer {
                if timer {
                    self.wake_at = None;
                }
                self.input.woke = if again { Some("again") } else if timer { Some("timer") } else { None };
                self.again_last = if again { Some(now) } else { None };
                self.again = false;
                self.tick_local(0.0);
            }
            return;
        }
        let dt = 1.0 / rate as f64;
        self.acc += elapsed;
        let mut steps = 0;
        while self.acc >= dt && steps < 5 {
            self.tick_local(dt);
            self.acc -= dt;
            steps += 1;
        }
        if steps == 5 {
            self.acc = 0.0; // falling behind: drop time rather than spiral
        }
    }

    /// Online play: lockstep. Each network tick sends our input for the tick
    /// `delay` ahead and runs the next tick once every player's input for it
    /// is here; until then the game waits (and keeps collecting our input).
    fn net_step(&mut self, elapsed: f64) {
        // A spectator's own input goes nowhere: in a game they came to from
        // the lobby, Escape takes them back there.
        if let Some(np) = &self.net
            && np.watching {
            let back = np.room.is_some() && self.input.pressed.contains("escape");
            self.input.clear_edges();
            if back {
                self.back_to_lobby(Some("you stopped watching".into()));
                return;
            }
        }
        let Some(np) = &mut self.net else { return };
        let mut dropped = false;
        while let Some(ev) = np.client.poll() {
            match ev {
                net::Event::Message(m) => {
                    let player = m.get("player").and_then(Value::as_u64).map(|p| p as usize);
                    match m.get("type").and_then(Value::as_str) {
                        Some("input") => {
                            let t = m.get("tick").and_then(Value::as_u64);
                            if let (Some(p), Some(t), Some(i)) = (player, t, m.get("input")) {
                                np.sync.receive(p, t, i.clone());
                            }
                        }
                        Some("hash") => {
                            if let (Sync::Roll(rp), Some(ack)) = (&mut np.sync, m.get("ack").and_then(Value::as_u64)) {
                                rp.acked(ack);
                            }
                            for (t, h) in net::hashes_in(&m) {
                                if let Some(p) = player
                                    && let Some(d) = np.check.theirs(p, t, h) {
                                    desync_found(np, &self.game, d);
                                }
                            }
                        }
                        Some("state") => {
                            let t = m.get("tick").and_then(Value::as_u64).unwrap_or(0);
                            let theirs = m.get("state").cloned().unwrap_or(Value::Null);
                            their_state(&self.game, player.unwrap_or(0), t, &theirs);
                        }
                        Some("away") => {
                            let p = player.unwrap_or(0);
                            let secs = m.get("seconds").and_then(Value::as_u64).unwrap_or(0);
                            println!("[net] player {} dropped out; the relay holds their seat for {secs} s", p + 1);
                            np.away.insert(p, Instant::now());
                        }
                        Some("back") => {
                            let p = player.unwrap_or(0);
                            println!("[net] player {} is back", p + 1);
                            np.away.remove(&p);
                        }
                        // Our seat, back over a new connection.
                        Some("welcome") if m["rejoined"] == true => np.reconnected(&m),
                        // Watching again: the log goes on from where we were.
                        Some("welcome") if m["watching"] == true && m.get("resume").is_some() && np.reconnect.is_some() => np.reconnected(&m),
                        // A plain welcome while reconnecting: the relay no
                        // longer has our game (it restarted), so it seated us
                        // in a new room of the same name.
                        Some("welcome") if np.reconnect.is_some() => np.end("the relay lost the room".into()),
                        Some("leave") => {
                            np.end(format!("player {} left the game", player.unwrap_or(0) + 1));
                        }
                        // An open room: someone came in or left, on a tick
                        // every machine runs with the new seats.
                        Some(kind @ ("joined" | "left")) => {
                            let p = player.unwrap_or(0);
                            if p != np.sync.me() {
                                let verb = if kind == "joined" { "joins" } else { "left" };
                                println!("[net] player {} {verb} (tick {})", p + 1, m.get("tick").and_then(Value::as_u64).unwrap_or(0));
                            }
                            np.away.remove(&p);
                            if let Err(e) = np.sync.change(&m) {
                                np.end(e);
                            }
                        }
                        Some("error") => {
                            let msg = m.get("message").and_then(Value::as_str).unwrap_or("error");
                            np.end(format!("relay: {msg}"));
                        }
                        _ => {}
                    }
                }
                net::Event::Closed(why) => {
                    if (np.secret.is_some() || np.watching) && np.gone.is_none() {
                        dropped = true;
                    } else {
                        np.end(format!("lost the relay: {why}"));
                    }
                    break;
                }
            }
        }
        // A dropped connection: try to get our seat back (now, then once a
        // second), playing on with the inputs that are here meanwhile. A
        // retry that fails waits for its turn rather than dialing again
        // every frame.
        let due = np.reconnect.is_none_or(|(_, next)| Instant::now() >= next);
        if np.gone.is_none() && (dropped || np.reconnect.is_some()) && due {
            np.reconnect();
        }
        // After a player leaves, the ticks whose inputs are all here still
        // run, so every machine sees the same last ticks (one of them may
        // be everybody going back to the lobby).
        if let Some(logged) = &mut np.sync_log
            && np.check.matched > *logged {
            *logged = np.check.matched;
            println!("[net] in sync at tick {}", np.check.matched.unwrap_or(0));
        }
        if np.catch_up > 0 && !np.confirmed && np.check.matched.is_some_and(|t| t + np.sync.delay() >= np.catch_up) {
            np.confirmed = true;
            println!("[net] caught up: the state hash matches the others' at tick {}", np.check.matched.unwrap_or(0));
        }
        if np.gone.is_some() && !np.sync.ready() {
            // A game from the lobby goes back there after a moment.
            let since = *np.gone_at.get_or_insert_with(Instant::now);
            if np.room.is_some() && since.elapsed() > Duration::from_secs(3) {
                let why = np.gone.clone().map(|g| g.trim_start_matches("[net] ").to_string());
                self.back_to_lobby(why);
            }
            return;
        }
        if np.sync.rollback() {
            self.roll_step(elapsed);
            return;
        }
        let rate = self.game.config.tick_rate;
        let turns = rate == 0;
        let dt = 1.0 / if turns { net::TURN_RATE } else { rate } as f64;
        self.acc += elapsed;
        let mut steps = 0;
        let began = Instant::now();
        loop {
            // The game may have gone back to the lobby in the last tick.
            let Some(np) = self.net.as_mut() else { return };
            // After rejoining, the log replays as fast as the game runs
            // (a bit each frame, so the window stays responsive).
            let catching = np.catching_up();
            if catching {
                self.acc = 0.0;
                if began.elapsed() > Duration::from_millis(50) {
                    return;
                }
            } else if self.acc < dt || steps >= 5 {
                break;
            }
            let Sync::Lock(lock) = &mut np.sync else { return };
            if !lock.ready() {
                if np.gone.is_none() {
                    np.stalled.get_or_insert_with(Instant::now);
                }
                self.acc = self.acc.min(dt);
                return;
            }
            np.stalled = None;
            // Our input goes through the wire format too, so every machine
            // hands YS the same values. While the log replays, our input is
            // already in it.
            let mine = net::player_input(self.input.to_json(0.0, 0));
            let mine = net::decode(&net::encode(&mine)).unwrap_or(mine);
            if let Some(tick) = lock.local(mine.clone()) {
                self.input.clear_edges();
                np.send_input(tick, mine);
            }
            let Sync::Lock(lock) = &mut np.sync else { return };
            let changes = lock.changes();
            let players = lock.take();
            if !catching {
                self.acc -= dt;
                steps += 1;
            }
            // Turn-based games update only when somebody pressed something.
            if !turns || changes.is_some() || players.iter().any(net::has_edge) {
                let inp = net::with_changes(net::merged_input(if turns { 0.0 } else { dt }, self.game.tick, players), changes);
                self.quiet = catching;
                self.game.catching_up = catching;
                self.tick_once(inp);
                self.quiet = false;
                self.game.catching_up = false;
            }
            // Every tick, compare state hashes with the others (unless that tick took the game back to the lobby). While the
            // log replays, only the ticks the others still remember.
            let Some(np) = self.net.as_mut() else { return };
            let t = np.sync.next();
            let recent = t + net::HASH_EVERY * net::HASHES_KEPT >= np.catch_up;
            if net::DesyncCheck::due_every(t, 1) && np.desync.is_none() && recent
                && let Some(h) = self.game.state_hash(t, net::DesyncCheck::forget(t)) {
                // Every tick is hashed, sent HASH_BATCH at a time.
                for msg in np.hashes.push(t, h, 1, net::HASH_BATCH) {
                    np.send_check(msg);
                }
                if let Some(d) = np.check.mine(t, h) {
                    desync_found(np, &self.game, d);
                }
            }
        }
        if steps == 5 {
            self.acc = 0.0;
        }
    }

    /// Online play by rollback (src/rollplay.rs, plan R3): re-run the
    /// ticks that ran on a wrong guess, settle the ticks every machine has
    /// confirmed, run new ticks on predicted inputs while the window
    /// allows (waiting, as lockstep does, past it), and draw once.
    fn roll_step(&mut self, elapsed: f64) {
        let mut moved = self.roll_back();
        self.roll_settle();
        let rate = self.game.config.tick_rate.max(1);
        let dt = 1.0 / rate as f64;
        let Some(np) = self.net.as_mut() else { return };
        let (catching, gone, watching) = (np.catching_up(), np.gone.is_some(), np.watching);
        let Sync::Roll(rp) = &mut np.sync else { return };
        // GAY_NET_SYNC_LOG=1 prints the overlay's line once a second too
        // (web/net-physics.e2e.mjs reads it).
        if rp.tick_stats() && np.sync_log.is_some() {
            println!("{}", rp.overlay());
        }
        self.acc += elapsed;
        // Time sync: one that runs ahead of the others lets a tick go by.
        // Measured once per tick due (not per frame: frames may come faster).
        if !catching && !gone && !watching && self.acc >= dt && rp.should_skip(rate) {
            self.acc = (self.acc - dt).max(0.0);
        }
        let mut steps = 0;
        let began = Instant::now();
        loop {
            let Some(np) = self.net.as_mut() else { return };
            let catching = np.catching_up();
            if catching {
                self.acc = 0.0;
                if began.elapsed() > Duration::from_millis(50) {
                    break;
                }
            } else if self.acc < dt || steps >= 5 {
                break;
            }
            let Sync::Roll(rp) = &mut np.sync else { return };
            // While the log replays after a rejoin, and once a player left,
            // nothing runs on a guess.
            let can = if catching || np.gone.is_some() { np.sync.ready() } else { rp.r.can_advance() };
            if !can {
                if np.gone.is_none() {
                    np.stalled.get_or_insert_with(Instant::now);
                }
                self.acc = self.acc.min(dt);
                break;
            }
            np.stalled = None;
            let mine = net::player_input(self.input.to_json(0.0, 0));
            let mine = net::decode(&net::encode(&mine)).unwrap_or(mine);
            let Sync::Roll(rp) = &mut np.sync else { return };
            let next = rp.r.next;
            if let Some(tick) = rp.r.local(mine.clone()) {
                rp.sent(tick);
                self.input.clear_edges();
                np.send_input(tick, mine);
            }
            self.roll_tick(next, true, catching);
            moved = true;
            if !catching {
                self.acc -= dt;
                steps += 1;
            }
        }
        if steps == 5 {
            self.acc = 0.0;
        }
        // Ticks that ran on real inputs settle at once.
        self.roll_settle();
        let Some(np) = self.net.as_mut() else { return };
        if let Sync::Roll(rp) = &np.sync {
            self.dev.net = Some(rp.overlay());
        }
        if moved {
            self.game.render();
        }
    }

    /// Run tick `t` (`first`: for the first time; `quiet`: catching up, so
    /// no one-shot sounds) from the state current now, kept first as
    /// frame `t`.
    fn roll_tick(&mut self, t: u64, first: bool, quiet: bool) {
        let Some(np) = self.net.as_mut() else { return };
        let Sync::Roll(rp) = &mut np.sync else { return };
        if let Err(e) = self.game.snap(t) {
            np.end(format!("rollback could not keep tick {t}: {e}"));
            return;
        }
        let step = rp.r.run(t);
        // The rate the frame had (a tick-rate effect rolls back with it).
        let dt = 1.0 / self.game.config.tick_rate.max(1) as f64;
        let input = net::with_changes(net::merged_input(dt, self.game.tick, step.inputs), step.changes);
        let started = Instant::now();
        let fx = self.game.advance(&input);
        self.dev.timed_tick(started.elapsed(), self.game.ys_time, self.game.hist_time, self.game.tick);
        let now = rp.ran(t, input, fx, first, quiet);
        self.finish_tick(now);
    }

    /// A guess turned out wrong: load the frame before the first tick that
    /// ran on it and run every tick since again, quietly and without view.
    /// Returns whether it did.
    fn roll_back(&mut self) -> bool {
        let Some(np) = self.net.as_mut() else { return false };
        let catching = np.catching_up();
        let Sync::Roll(rp) = &mut np.sync else { return false };
        let Some(from) = rp.r.rollback_to() else { return false };
        let to = rp.r.next;
        rp.rolled_back(to - from);
        if let Err(e) = self.game.load(from) {
            np.end(format!("rollback could not go back to tick {from}: {e}"));
            return false;
        }
        for t in from..to {
            self.roll_tick(t, false, catching);
        }
        true
    }

    /// Ticks that ran on real inputs only and never run again: record
    /// them, hash them for the desync check, carry out the effects that
    /// waited for them (saves, the lobby, the window...) and forget their
    /// frames.
    fn roll_settle(&mut self) {
        let mut gone = Vec::new();
        while let Some(np) = self.net.as_mut() {
            let Sync::Roll(rp) = &mut np.sync else { break };
            let u = rp.done;
            if u >= rp.r.settled() {
                break;
            }
            rp.done += 1;
            let next = rp.r.next;
            let ack = rp.ack();
            let (input, commits) = rp.settle(u);
            let catching = u + np.sync.delay() < np.catch_up;
            if let (Some(f), Some(i)) = (&mut self.record, &input) {
                let _ = writeln!(f, "{i}");
            }
            // The state after tick u, hashed under u + 1 as lockstep does:
            // frame u + 1, or the current state when u + 1 has not run.
            let t = u + 1;
            let recent = t + net::HASH_EVERY * net::HASHES_KEPT >= np.catch_up;
            if np.desync.is_none() && recent {
                let forget = net::DesyncCheck::forget(t);
                let h = if t == next { self.game.state_hash(t, forget) } else { self.game.frame_hash(t, t, forget) };
                if let Some(h) = h {
                    for mut msg in np.hashes.push(t, h, 1, net::HASH_BATCH) {
                        if let Some(a) = ack {
                            msg["ack"] = json!(a);
                        }
                        np.send_check(msg);
                    }
                    if let Some(d) = np.check.mine(t, h) {
                        desync_found(np, &self.game, d);
                    }
                }
            }
            gone.push(u);
            if !commits.is_empty() {
                self.game.catching_up = catching;
                let fx = self.game.commit_saves(commits);
                self.game.catching_up = false;
                self.finish_tick(fx);
            }
        }
        if self.net.is_some() {
            self.game.drop_frames(&gone);
        }
    }

    fn redraw(&mut self) {
        if self.closing {
            return;
        }
        let logical = self.logical();
        let Some(w) = &mut self.win else { return };
        w.gpu.scaling = self.game.config.scale;
        w.gpu.linear = self.game.config.linear;
        if let Some(p) = w.gpu.set_hdr(self.game.config.hdr) {
            eprintln!("{p}");
        }
        if self.game.config.looks != w.looks {
            self.game.config.looks.apply(&w.looks, &w.window);
            w.looks = windowfx::Looks { transparent: w.looks.transparent, ..self.game.config.looks };
        }
        w.gpu.set_font_fallbacks(&self.game.config.font_fallbacks);
        let frame = match w.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => {
                w.surface.configure(&w.gpu.device, &w.surface_config);
                // No frame this time: try again on the next wake, or an
                // idle game would show a stale picture until an event.
                self.dirty = true;
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        let size = (w.surface_config.width, w.surface_config.height);
        if self.hosts.used {
            self.hosts.sync(&mut w.gpu);
        }
        for p in w.gpu.set_shaders(&self.hosts.shaders(&self.game.shaders)) {
            eprintln!("{p}");
        }
        w.gpu.set_particles(&self.hosts.particles(&self.game.particles));
        w.gpu.vfx_quality = self.vfx_quality.or(self.game.config.vfx_quality).unwrap_or(1.0);
        w.gpu.time = self.game.time();
        self.dev.frames.set_rate(self.game.config.tick_rate);
        self.dev.frame();
        self.dev.gpu_frame(w.gpu.gpu_timing(), w.gpu.gpu_ms());
        let scale = gpu::viewport(size, logical, w.gpu.scaling)[2] / logical.0 as f32;
        let ui = w.window.scale_factor().round().max(1.0) as f32;
        let state = self.dev.wants_state(self.game.tick).then(|| self.game.state().clone());
        if self.dev.overlay {
            self.dev.mem = memprof::overlay(&self.game.mem);
        }
        w.gpu.hud = self.dev.hud(state.as_ref(), self.game.tick, self.game.view.nodes(), logical, scale, ui);
        let net_problem = self.net.as_ref().and_then(NetPlay::problem);
        let problems = w.gpu.render(
            &view,
            size,
            logical,
            self.game.config.background,
            self.game.view.nodes(),
            self.player_error.as_deref().or(self.game.error.as_deref()).or(net_problem.as_deref()),
        );
        for p in problems.into_iter().take(3) {
            if self.reported_draw.insert(p.clone()) {
                eprintln!("draw: {p}");
            }
        }
        w.gpu.queue.present(frame);
        self.desk.present(&mut w.gpu);
    }
}

/// `zoom: auto`: the biggest whole zoom at which a `canvas` sized window
/// fits a `screen` (both in logical pixels), leaving room for the window's
/// frame and the desktop's bars; at least 1.
fn auto_zoom(canvas: (u32, u32), screen: (f64, f64)) -> f64 {
    let fit = (screen.0 * 0.9 / canvas.0.max(1) as f64).min(screen.1 * 0.85 / canvas.1.max(1) as f64);
    if fit.is_finite() { fit.floor().max(1.0) } else { 1.0 }
}

/// The event loop. A game that places its windows (`window-moves`) runs
/// through X11 on a Wayland desktop that has XWayland, since Wayland can't
/// tell a window where it is or move it.
fn event_loop(window_moves: bool) -> Result<EventLoop<()>> {
    #[cfg(target_os = "linux")]
    if window_moves && std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var_os("DISPLAY").is_some() {
        use winit::platform::x11::EventLoopBuilderExtX11;
        return EventLoop::builder().with_x11().build().context(NO_DISPLAY);
    }
    let _ = window_moves;
    EventLoop::new().context(NO_DISPLAY)
}

/// What to say when no window can be opened.
const NO_DISPLAY: &str = "could not open a window (on Linux: is a desktop running, with DISPLAY or WAYLAND_DISPLAY set?)";

/// What to tell a player whose machine has no GPU the engine can use.
const NO_GPU: &str = "no graphics adapter the engine can use. GAY Engine draws with Vulkan, Metal, \
DirectX 12 or OpenGL; updating the graphics drivers usually fixes this";

impl App {
    /// Open the window and set up the GPU, with readable errors.
    fn open_window(&mut self, el: &ActiveEventLoop) -> Result<()> {
        let cfg = &self.game.config;
        let zoom = match el.primary_monitor().or_else(|| el.available_monitors().next()) {
            Some(m) if cfg.zoom_auto => {
                let (size, k) = (m.size(), m.scale_factor().max(0.01));
                auto_zoom((cfg.width, cfg.height), (size.width as f64 / k, size.height as f64 / k))
            }
            _ => cfg.zoom,
        };
        let attrs = Window::default_attributes()
            .with_title(&cfg.title)
            .with_inner_size(winit::dpi::LogicalSize::new(cfg.width as f64 * zoom, cfg.height as f64 * zoom))
            .with_fullscreen(cfg.fullscreen.then_some(winit::window::Fullscreen::Borderless(None)))
            .with_window_icon(cfg.icon.as_ref().and_then(|n| windowfx::window_icon(&self.game.dir.join("assets"), n)))
            .with_transparent(cfg.looks.transparent)
            .with_decorations(cfg.looks.decorations)
            .with_window_level(cfg.looks.level());
        self.cfg_fullscreen = cfg.fullscreen;
        let looks = cfg.looks;
        let window = Arc::new(el.create_window(attrs).context(NO_DISPLAY)?);
        // The rest of the looks are set; clicks are the one left.
        looks.apply(&windowfx::Looks { click_through: false, ..looks }, &window);
        let surface = self.instance.create_surface(window.clone()).context(NO_GPU)?;
        let (mut gpu, adapter) =
            pollster::block_on(gpu::Gpu::new(&self.instance, Some(&surface), None, packs::GameAssets::of(&self.game.dir)))
                .context(NO_GPU)?;
        let size = window.inner_size();
        let mut surface_config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .context("the graphics adapter can't draw to this window; updating the graphics drivers may help")?;
        surface_config.format = gpu.format;
        if looks.transparent {
            match gpu::see_through_mode(&surface.get_capabilities(&adapter).alpha_modes) {
                Some(m) => {
                    surface_config.alpha_mode = m;
                    gpu.transparent = true;
                }
                None => eprintln!("transparent: this graphics driver only draws opaque windows, so the window is opaque"),
            }
        }
        surface.configure(&gpu.device, &surface_config);
        self.last = Instant::now();
        // init's meshes exist before the first frame draws the view that names them.
        for e in self.game.take_init_meshes() {
            gpu.mesh_effect(&e);
        }
        // Wayland can't tell or set where a window is.
        self.desk.moves = window.outer_position().is_ok();
        self.win = Some(Win { window, surface, surface_config, gpu, looks, adapter });
        self.update_screen();
        Ok(())
    }

    /// The engine panicked while handling an event (the panic hook has
    /// written the crash log): stop the game and show the crash screen.
    fn crash(&mut self, el: &ActiveEventLoop, payload: Box<dyn std::any::Any + Send>) {
        let msg = crash::payload_text(&*payload);
        let log = crash::last().map(|(_, p)| p);
        self.crashed = Some(crash::screen_text(&msg, log.as_deref()));
        self.crash_frames = 5;
        self.fatal = Some(anyhow::anyhow!("the engine crashed: {msg}"));
        self.audio = Audio::silent();
        match &self.win {
            Some(w) => w.window.request_redraw(),
            None => el.exit(),
        }
    }

    /// Events after a crash: only closing, Esc, resizing and drawing the
    /// crash screen. A crash screen that can't be drawn ends the run.
    fn crashed_event(&mut self, el: &ActiveEventLoop, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::KeyboardInput { event, .. }
                if event.physical_key == PhysicalKey::Code(KeyCode::Escape) && event.state == ElementState::Pressed =>
            {
                el.exit()
            }
            WindowEvent::Resized(size) => {
                if let Some(w) = &mut self.win {
                    w.surface_config.width = size.width.max(1);
                    w.surface_config.height = size.height.max(1);
                    w.surface.configure(&w.gpu.device, &w.surface_config);
                    w.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                self.crash_frames = self.crash_frames.saturating_sub(1);
                self.draw_crash_screen();
            }
            _ => {}
        }
    }

    fn draw_crash_screen(&mut self) {
        let logical = self.logical();
        let (Some(w), Some(text)) = (&mut self.win, &self.crashed) else { return };
        let frame = match w.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => {
                w.surface.configure(&w.gpu.device, &w.surface_config);
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        let size = (w.surface_config.width, w.surface_config.height);
        w.gpu.hud.clear();
        w.gpu.render(&view, size, logical, [0.03, 0.03, 0.05, 1.0], &[] as &[Value], Some(text));
        w.gpu.queue.present(frame);
    }

    /// An event of one of the game's extra windows (`id`): its own size,
    /// place, focus and closing, and the mouse over it in its canvas's
    /// pixels; keys, buttons and the wheel go to the game as from the main window.
    fn on_extra_event(&mut self, el: &ActiveEventLoop, id: &str, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                self.desk.close(id);
                self.dirty = true;
            }
            WindowEvent::Resized(size) => {
                if let Some(w) = &self.win {
                    self.desk.resized(id, &w.gpu, size.width, size.height);
                }
                self.dirty = true;
            }
            WindowEvent::Moved(_) => {
                if let Some(w) = &self.win {
                    self.desk.moved(id, &w.window);
                }
                self.dirty = true;
            }
            WindowEvent::Focused(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.desk.changed = true;
                self.dirty = true;
            }
            WindowEvent::RedrawRequested => self.dirty = true,
            WindowEvent::CursorLeft { .. } => self.input.mouse_left(),
            WindowEvent::CursorMoved { position, .. } => {
                let (Some(x), Some(w)) = (self.desk.extras.get(id), &self.win) else { return };
                if self.desk.mouse_in.as_deref() != Some(id) {
                    self.input.mouse_left();
                    self.desk.mouse_in = Some(id.to_string());
                }
                // The canvas is stretched over the window.
                let px = x.window.inner_size();
                let (cw, ch) = w.gpu.canvas_size(&x.canvas).unwrap_or((px.width.max(1), px.height.max(1)));
                let mx = position.x as f32 * cw as f32 / px.width.max(1) as f32;
                let my = position.y as f32 * ch as f32 / px.height.max(1) as f32;
                self.input.move_mouse(mx, my);
            }
            e @ (WindowEvent::KeyboardInput { .. }
            | WindowEvent::ModifiersChanged(_)
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::Ime(_)) => self.on_window_event(el, e),
            _ => {}
        }
    }

    fn on_window_event(&mut self, el: &ActiveEventLoop, event: WindowEvent) {
        // Anything but the pointer moving may change the picture (a resize,
        // a dev-tools key, focus): draw the next frame. A mouse move that
        // wakes the game draws through its update.
        if !matches!(event, WindowEvent::CursorMoved { .. } | WindowEvent::AxisMotion { .. } | WindowEvent::RedrawRequested) {
            self.dirty = true;
        }
        match event {
            WindowEvent::CloseRequested => {
                if self.asks_before_close() {
                    // The game decides: it may ask about unsaved work, then
                    // quit with a `quit` effect.
                    self.close_asked = true;
                } else {
                    self.closing = true;
                    el.exit();
                }
            }
            WindowEvent::Resized(size) => {
                // A resize arriving while the window goes away (or a
                // minimized, zero-size one) must not reconfigure the surface.
                if let Some(w) = &mut self.win
                    && !self.closing
                    && size.width > 0
                    && size.height > 0 {
                    w.surface_config.width = size.width;
                    w.surface_config.height = size.height;
                    // The window may be gone already (destroyed from outside,
                    // which sends no CloseRequested): a surface that can't be
                    // configured ends the run instead of panicking.
                    let scope = w.gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
                    w.surface.configure(&w.gpu.device, &w.surface_config);
                    if pollster::block_on(scope.pop()).is_some() {
                        self.closing = true;
                        return el.exit();
                    }
                }
                self.update_screen();
            }
            WindowEvent::Destroyed => {
                self.closing = true;
                el.exit();
            }
            WindowEvent::ScaleFactorChanged { .. } => self.update_screen(),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            // Alt+Tab and friends: the key ups go to the other window.
            WindowEvent::Focused(false) => {
                self.input.release_all();
                self.mods = Default::default();
                if let Some(w) = &self.win {
                    self.cursors.focus(&w.window, false);
                }
                self.input.set_locked(self.cursors.locked());
            }
            WindowEvent::Focused(true) => {
                if let Some(w) = &self.win {
                    self.cursors.focus(&w.window, true);
                }
                self.input.set_locked(self.cursors.locked());
            }
            WindowEvent::CursorLeft { .. } => self.input.mouse_left(),
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    // F11 or Alt+Enter toggles fullscreen; the game never sees it.
                    let alt_enter = code == KeyCode::Enter && self.input.held.contains("alt");
                    if code == KeyCode::F11 || alt_enter {
                        if let (Some(w), ElementState::Pressed, false) = (&self.win, event.state, event.repeat) {
                            set_fullscreen(&w.window, w.window.fullscreen().is_none());
                        }
                        return;
                    }
                    // Pausing or rewinding one machine would break lockstep.
                    if self.net.is_some() && code == KeyCode::F2 {
                        return;
                    }
                    if self.dev_key(code, event.state, event.repeat) {
                        return;
                    }
                }
                if event.state == ElementState::Pressed {
                    // Ctrl, Alt or Cmd with a letter is a shortcut, not typing (#505).
                    let m = self.mods;
                    let types = Input::types_with(m.control_key(), m.alt_key(), m.super_key(), cfg!(target_os = "macos"));
                    if let (Some(t), true) = (&event.text, types) {
                        self.input.type_text(t);
                    }
                    let paste_key = event.physical_key == PhysicalKey::Code(KeyCode::KeyV);
                    if paste_key && !event.repeat && (self.mods.control_key() || self.mods.super_key()) {
                        self.input.paste += &self.clipboard.paste();
                    }
                }
                if let Some(k) = match event.physical_key {
                    PhysicalKey::Code(code) => keys::key_name(code),
                    _ => None,
                } {
                    match event.state {
                        ElementState::Pressed => {
                            self.input.key_press(k, event.repeat, self.game.config.tick_rate == 0)
                        }
                        ElementState::Released => self.input.key(k, false),
                    }
                }
            }
            WindowEvent::Ime(ime) => match ime {
                winit::event::Ime::Commit(t) => self.input.ime_commit(&t),
                winit::event::Ime::Preedit(t, c) => self.input.ime_preedit(&t, c),
                winit::event::Ime::Disabled => self.input.ime_preedit("", None),
                winit::event::Ime::Enabled => {}
            },
            WindowEvent::CursorMoved { position, .. } => {
                if self.desk.mouse_in.as_deref() != Some(desk::MAIN) {
                    // Back from another window: the jump is not motion.
                    self.input.mouse_left();
                    self.desk.mouse_in = Some(desk::MAIN.to_string());
                }
                if let Some((x, y)) = self.to_canvas(position) {
                    self.input.move_mouse(x, y);
                }
            }
            WindowEvent::Moved(_) => self.desk.changed = true,
            WindowEvent::Touch(t) => {
                let phase = match t.phase {
                    TouchPhase::Started if self.dev.paused => None,
                    TouchPhase::Started => Some("start"),
                    TouchPhase::Moved => Some("move"),
                    TouchPhase::Ended | TouchPhase::Cancelled => Some("end"),
                };
                if let (Some(phase), Some((x, y))) = (phase, self.to_canvas(t.location)) {
                    self.input.touch(t.id, phase, x, y, platform::native_now());
                }
            }
            WindowEvent::MouseInput { state, button, .. } if !self.dev.paused => {
                if let Some(b) = keys::mouse_button_name(button) {
                    self.input.mouse_button(b, state == ElementState::Pressed, platform::native_now());
                }
            }
            WindowEvent::MouseWheel { delta, .. } if !self.dev.paused => {
                // In lines, +y down. Touchpads report pixels: ~20 per line.
                let (x, y) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x, -y),
                    MouseScrollDelta::PixelDelta(p) => (p.x as f32 / 20.0, -p.y as f32 / 20.0),
                };
                self.input.scroll(x, y);
            }
            // The game steps in about_to_wait; a frame only draws.
            WindowEvent::RedrawRequested => {
                self.dirty = false;
                self.redraw();
            }
            _ => {}
        }
    }

    /// Whether to draw a frame now: after anything that may have changed the
    /// picture, and always while the dev tools, hosted games, online play or
    /// the crash screen show things that change on their own (#471, #492).
    fn wants_frame(&self) -> bool {
        self.dirty
            || self.dev.overlay
            || self.dev.paused
            || self.hosts.used
            || self.net.is_some()
            || (self.crashed.is_some() && self.crash_frames > 0)
    }

    /// When the loop should look again: the next tick of a game that ticks,
    /// a pending `update-again` or `wake-in`, else after IDLE_POLL.
    fn next_wake(&self) -> Instant {
        let now = Instant::now();
        // The accumulator's next tick: offline, online and in a replay
        // (which plays a turn-based recording at 4 inputs a second).
        let per = match self.game.config.tick_rate {
            0 if self.replay.is_some() => 0.25,
            0 => 0.0,
            r => 1.0 / r as f64,
        };
        if per > 0.0 && !self.dev.paused {
            let left = (per - self.acc).max(0.0);
            return now + Duration::from_secs_f64(left).min(IDLE_POLL);
        }
        let mut at = now + IDLE_POLL;
        if self.again {
            at = at.min(self.again_last.map_or(now, |t| t + AGAIN_EVERY));
        }
        if let Some(w) = self.wake_at {
            at = at.min(w);
        }
        at.max(now)
    }

}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_some() || self.crashed.is_some() || self.fatal.is_some() {
            return;
        }
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.open_window(el))) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                self.fatal = Some(e);
                el.exit();
            }
            Err(p) => self.crash(el, p),
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.crashed.is_some() {
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.crashed_event(el, event))).is_err() {
                el.exit();
            }
            return;
        }
        // A bundled game stopped by an error: Esc quits, as the screen says.
        if let (true, Some(_), WindowEvent::KeyboardInput { event: k, .. }) = (self.bundled, &self.player_error, &event)
            && k.physical_key == PhysicalKey::Code(KeyCode::Escape) && k.state == ElementState::Pressed {
            return el.exit();
        }
        let extra = self.desk.id_of(id).map(str::to_string);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match extra {
            Some(x) => self.on_extra_event(el, &x, event),
            None => self.on_window_event(el, event),
        }));
        if let Err(p) = r {
            self.crash(el, p);
        }
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: winit::event::DeviceId, event: winit::event::DeviceEvent) {
        // A locked pointer's motion (raw, so it goes on at the window's edge),
        // in canvas pixels.
        if let winit::event::DeviceEvent::MouseMotion { delta } = event
            && self.input.locked
            && !self.dev.paused
            && let Some(w) = &self.win {
            let logical = self.logical();
            let size = (w.surface_config.width, w.surface_config.height);
            let [_, _, vw, vh] = gpu::viewport(size, logical, self.game.config.scale);
            if vw > 0.0 && vh > 0.0 {
                self.input.move_locked(delta.0 as f32 * logical.0 as f32 / vw, delta.1 as f32 * logical.1 as f32 / vh);
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.closing {
            return el.exit();
        }
        // An image cursor the last update asked for (it needs the event loop).
        if let Some(w) = &self.win {
            self.cursors.flush(el, &w.window);
        }
        // Step the game here, not when a frame draws, so a frame is drawn
        // only when the picture may have changed (#471, #492). After its
        // first few frames, the crash screen is drawn when the window asks
        // (resize, expose).
        if self.crashed.is_none() && self.win.is_some() {
            if let Err(p) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.step())) {
                return self.crash(el, p);
            }
            if self.closing {
                return el.exit();
            }
        }
        if self.desk.has_queued()
            && let Some(w) = &mut self.win
        {
            self.desk.flush(el, &w.window, &self.instance, &w.adapter, &mut w.gpu);
            self.dirty = true;
        }
        if let Some(w) = &self.win
            && self.wants_frame() {
            w.window.request_redraw();
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next_wake()));
    }
}

//--------------------------------------------------------------- recording

/// Recording format (JSON lines): first line {"format": 1, "engine":
/// "0.1.0", "seed": N, "saves": {...}, "scenes": "hash"}, then one input per
/// update. "format" is `version::RECORDING_FORMAT` (missing is 1, a newer one
/// is refused), "engine" the version that recorded it (only shown). "saves" holds the save slots
/// the game started with, "scenes" a hash of its scene and prefab files,
/// "locales" the player's languages (`tr` text can reach the state),
/// "packs" the id of its package files (`package::Lock::id`, null for none).
/// An online game's header also has "net" ({"me": n, "players": n}, what
/// init saw as env.net), and its inputs are the merged ones, with "players".
pub(crate) struct Recording {
    pub seed: u64,
    pub saves: Saves,
    pub net: Value,
    pub inputs: VecDeque<Value>,
    /// Hash of the scene and prefab files the recording started with (see
    /// src/scenes.rs). Older recordings don't have one.
    pub scenes: Option<String>,
    /// Runtime version that recorded this file (`"ysc 0.1.0"`; `"libys"` from 0.2 and before).
    pub runtime: Option<String>,
    /// The player's languages when it was recorded. Older recordings don't
    /// have them.
    pub locales: Option<Vec<String>>,
    /// The id of the package files it was recorded with (Some(None): the
    /// game had none). Recordings from before 0.3 don't say.
    pub packs: Option<Option<String>>,
}

impl Recording {
    /// Say so when the game's scene files are not the ones recorded with:
    /// the replay starts from today's files, so it may play out differently.
    pub fn check_scenes(&self, game: &Game) {
        if let Some(h) = &self.scenes
            && *h != game.scenes.hash() {
            eprintln!("warning: the scene files changed since this was recorded, so the replay may differ");
        }
    }

    /// Say so when the game's packages (plugins.lock) are not the ones
    /// recorded with: their files reach the state, so it may play out
    /// differently.
    pub fn check_packs(&self, game: &Game) {
        if let Some(rec) = &self.packs
            && *rec != package::game_packs(&game.dir, &game::wanted_plugins(&platform::Native, &game.dir).0) {
            eprintln!("warning: the game's packages (plugins.lock) changed since this was recorded, so the replay may differ");
        }
    }

    /// Warn when replaying on a different runtime than the one that recorded it.
    pub fn check_runtime(&self, game: &Game) {
        if let Some(rt) = &self.runtime {
            let have = game.runtime_version();
            if *rt != have {
                eprintln!("warning: recorded on {rt}, replaying on {have}; behavior may differ");
            }
        }
    }
}

pub(crate) fn read_recording(path: &Path) -> Result<Recording> {
    let text = std::fs::read_to_string(path).with_context(|| format!("opening {}", path.display()))?;
    let load::Recording { head, inputs } = load::load::<load::Recording>(&text).with_context(|| format!("reading {}", path.display()))?;
    version::check_format(&path.display().to_string(), &head, version::RECORDING_FORMAT)?;
    let seed = head.get("seed").and_then(Value::as_u64).context("recording header needs a seed")?;
    let saves = Saves::memory(head.get("saves").and_then(Value::as_object).cloned().unwrap_or_default());
    let inputs = VecDeque::from(inputs);
    let net = head.get("net").cloned().unwrap_or(Value::Null);
    let scenes = head.get("scenes").and_then(Value::as_str).map(str::to_string);
    let runtime = head.get("runtime").and_then(Value::as_str).map(str::to_string);
    let locales = head.get("locales").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect());
    let packs = head.get("packs").map(|p| p.as_str().map(str::to_string));
    Ok(Recording { seed, saves, net, inputs, scenes, runtime, locales, packs })
}

//--------------------------------------------------------------------- CLI

struct Args {
    cmd: String,
    dir: PathBuf,
    seed: Option<u64>,
    record: Option<PathBuf>,
    input: Option<PathBuf>,
    out: Option<PathBuf>,
    ticks: Option<u64>,
    at: Vec<u64>,
    state: Option<PathBuf>,
    saves: Option<PathBuf>,
    /// `test`: only run test files whose name contains this.
    filter: Option<String>,
    mute: bool,
    /// `run --net URL`: play online through the relay at URL.
    net: Option<String>,
    /// `run --net URL --watch`: watch the room's game instead of playing.
    watch: bool,
    players: usize,
    /// `--delay`: None takes the default for the game's netcode.
    delay: Option<u64>,
    /// `--netcode rollback|lockstep`, over the game's `netcode` config (to
    /// try a game both ways).
    netcode: Option<bool>,
    /// `run --relay URL`: start in that relay's lobby.
    relay: Option<String>,
    /// `run --name N` and `--meta JSON`: what this player tells the others
    /// in their hello (env.net.meta; `--name` is its "name").
    meta: serde_json::Map<String, Value>,
    /// `edit --editor DIR`: run the editor game from DIR instead of the
    /// one built into the binary.
    editor: Option<PathBuf>,
    /// `edit --cmd CMDS`: run editor commands without a window
    /// (src/editcmd.rs); "-" reads them from stdin.
    cmds: Option<String>,
    /// `run --profile` / `shot --profile`: count calls and time per YS
    /// function (ysc) and print the table at the end (src/profiler.rs).
    profile: bool,
    /// `--profile-out`, `--flame`, `--trace`: profile files written at the
    /// end (each turns `profile` on).
    prof: profiler::Opts,
    /// `run --history N`: states kept for time travel (0: none), over the game's `history` config.
    history: Option<usize>,
    /// `movie --from/--to/--fps/--scale` (src/movie.rs).
    movie: movie::Opts,
    /// `--locale CODE[,CODE..]`: the player's languages for `tr`, in place
    /// of the system's (docs/prelude/lang.md).
    locale: Option<Vec<String>>,
    /// `--server NAME=URL` (repeatable): config servers pointed elsewhere.
    servers: Vec<(String, String)>,
    /// `--vfx-quality Q`: the share of cosmetic particles drawn, 0..1. `run`
    /// takes the game's `vfx-quality` config without it; `shot`, `movie`
    /// and the editor's `--cmd` shots draw them all (1) unless it is given.
    vfx_quality: Option<f64>,
    /// `vfx-strip --times/--cell/--cols/--origin/--with/--burst` (src/vfxstrip.rs).
    strip: vfxstrip::Opts,
    /// `run --secrets auto|keychain|file`: where the secret effect keeps
    /// secrets (src/secrets.rs); `GAY_SECRETS` without it.
    secrets: Option<String>,
    /// `run --sandboxed`: a game someone else made, given only `allow`
    /// (`--allow`, src/sandbox.rs).
    sandboxed: bool,
    allow: sandbox::Allow,
}

/// `gay --help` prints it; a command line that does not parse fails with it.
const USAGE: &str = "usage:\n  gay --help | --version\n  gay run <game-dir> [--profile] [--profile-out F.json] [--flame F.svg|F.folded] [--trace F.json] [--seed N] [--record FILE] [--replay FILE] [--history N] [--mute] [--net ws://HOST:PORT/ROOM [--players N] [--delay N] [--netcode rollback] [--watch]] [--relay ws://HOST:PORT] [--locale CODE] [--vfx-quality Q] [--secrets auto|keychain|file] [--server NAME=URL] [--sandboxed [--allow all|net|notify|open|secrets|http-local|http=HOST,..]]\n  gay edit <dir> [--editor DIR] [--seed N] [--record FILE] [--mute] [--cmd CMDS|-]\n  gay serve [--port N] [--host ADDR] [--token T] [--jwt-key KEY|FILE [--jwt-issuer ISS] [--jwt-audience AUD]]\n  gay token keygen|new|check ...\n  gay replay <game-dir> <FILE>\n  gay shot <game-dir> --out FILE.png [--scale N] [--profile] [--profile-out F.json] [--flame F.svg|F.folded] [--trace F.json] [--input FILE] [--ticks N] [--at T1,T2] [--seed N] [--state FILE.json] [--saves DIR] [--locale CODE] [--vfx-quality Q]\n  gay movie <game-dir> --input FILE --out DIR|FILE.gif|FILE.mp4 [--from SECS] [--to SECS] [--fps N] [--scale N] [--mute] [--seed N] [--saves DIR] [--locale CODE] [--vfx-quality Q]\n  gay vfx-strip <game-dir> <particles> --out FILE.png [--times T1,T2,..] [--seed N] [--cell WxH] [--cols N] [--origin X,Y] [--with JSON] [--burst N] [--vfx-quality Q]\n  gay test <game-dir> [NAME] [--locale CODE]\n  gay doc [<dir>|<plugin>...] [--out DIR] [--private] [--no-prelude] [--no-builtin] [--missing]\n  gay bench [--rollback [--input FILE]] [--games DIR] [--only NAME,..] [--update] [--tolerance PCT] [--gpu]\n  gay bundle <game-dir> --out DIR|FILE.zip [--web]\n  gay secrets [list] | forget <game-dir|id>\n  gay pkg add|update|install|verify|list|remove <game-dir>|--editor ...\n  gay fmt <game-dir|file.ys>... [--check]\n  gay lint <game-dir|script.ys>... [-D|-W|-A RULE]... [--max-line N] [--no-layout] [--strict] [--json] | --rules | --explain RULE\n  gay lsp [--stdio]\n  gay licenses [--self | --web] [--yaml]\n  gay sbom <game-dir>|--engine [--web] [--out FILE]\n  gay script FILE.ys [ARGS..]\n  gay dump <game-dir> [--seed N]";

fn parse_args() -> Result<Args> {
    parse_args_from(cli_args().skip(1))
}

fn parse_args_from(mut it: impl Iterator<Item = String>) -> Result<Args> {
    let usage = USAGE;
    let cmd = it.next().context(usage)?;
    let dir = PathBuf::from(it.next().context(usage)?);
    let mut a = Args { cmd, dir, seed: None, record: None, input: None, out: None, ticks: None, at: vec![], state: None, saves: None, filter: None, mute: false, net: None, watch: false, players: 0, delay: None, netcode: None, relay: None, meta: Default::default(), editor: None, cmds: None, profile: false, history: None, locale: None, movie: Default::default(), vfx_quality: None, strip: Default::default(), prof: Default::default(), secrets: None, servers: vec![], sandboxed: false, allow: Default::default() };
    let mut replay_flag = false;
    while let Some(flag) = it.next() {
        if flag == "--mute" {
            a.mute = true;
            continue;
        }
        if flag == "--sandboxed" && a.cmd == "run" {
            a.sandboxed = true;
            continue;
        }
        if flag == "--profile" && matches!(a.cmd.as_str(), "run" | "shot") {
            a.profile = true;
            continue;
        }
        let mut val = || it.next().with_context(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--profile-out" if matches!(a.cmd.as_str(), "run" | "shot") => {
                a.prof.out = Some(val()?.into());
                a.profile = true;
            }
            "--flame" if matches!(a.cmd.as_str(), "run" | "shot") => {
                a.prof.flame = Some(val()?.into());
                a.profile = true;
            }
            "--trace" if matches!(a.cmd.as_str(), "run" | "shot") => {
                a.prof.trace = Some(val()?.into());
                a.profile = true;
            }
            "--seed" => a.seed = Some(val()?.parse()?),
            "--secrets" if a.cmd == "run" => a.secrets = Some(val()?),
            "--allow" if a.cmd == "run" => a.allow.add(&val()?)?,
            "--server" => {
                let v = val()?;
                let (name, url) = v.split_once('=').filter(|(n, u)| !n.is_empty() && !u.is_empty()).with_context(|| format!("--server wants NAME=URL, not {v:?}"))?;
                a.servers.push((name.to_string(), url.to_string()));
            }
            "--locale" => a.locale = Some(val()?.split(',').map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()),
            "--record" => a.record = Some(val()?.into()),
            "--replay" if a.cmd == "run" => {
                anyhow::ensure!(!replay_flag, "--replay given more than once");
                anyhow::ensure!(a.input.is_none(), "--replay cannot be used with --input");
                a.input = Some(val()?.into());
                replay_flag = true;
            }
            "--input" => {
                anyhow::ensure!(!replay_flag, "--replay cannot be used with --input");
                a.input = Some(val()?.into());
            }
            "--out" => a.out = Some(val()?.into()),
            "--ticks" => a.ticks = Some(val()?.parse()?),
            "--state" => a.state = Some(val()?.into()),
            "--saves" => a.saves = Some(val()?.into()),
            "--net" => a.net = Some(val()?),
            "--relay" => a.relay = Some(val()?),
            "--name" => {
                a.meta.insert("name".into(), json!(val()?));
                relay::check_meta(Some(&Value::Object(a.meta.clone()))).map_err(|e| anyhow::anyhow!("--name: {e}"))?;
            }
            "--meta" => {
                let m = load::load::<load::Json>(val()?.as_bytes()).map_err(|e| anyhow::anyhow!("--meta wants a JSON map: {e}"))?.0;
                a.meta.extend(relay::check_meta(Some(&m)).map_err(|e| anyhow::anyhow!("--meta: {e}"))?);
                relay::check_meta(Some(&Value::Object(a.meta.clone()))).map_err(|e| anyhow::anyhow!("--meta: {e}"))?;
            }
            "--editor" => a.editor = Some(val()?.into()),
            "--cmd" if a.cmd == "edit" => a.cmds = Some(val()?),
            "--players" => a.players = val()?.parse()?,
            "--watch" if a.cmd == "run" => a.watch = true,
            "--delay" => a.delay = Some(val()?.parse()?),
            "--netcode" => a.netcode = Some(match val()?.as_str() {
                "rollback" => true,
                "lockstep" => false,
                n => bail!("--netcode {n}: use lockstep or rollback"),
            }),
            "--from" if a.cmd == "movie" => a.movie.from = Some(val()?.parse()?),
            "--to" if a.cmd == "movie" => a.movie.to = Some(val()?.parse()?),
            "--fps" if a.cmd == "movie" => a.movie.fps = Some(val()?.parse()?),
            "--scale" if a.cmd == "movie" || a.cmd == "shot" => a.movie.scale = Some(val()?.parse()?),
            "--history" if a.cmd == "run" => a.history = Some(val()?.parse().context("--history needs a whole number of states (0 for none)")?),
            "--vfx-quality" => {
                let q: f64 = val()?.parse().context("--vfx-quality needs a number from 0 to 1")?;
                anyhow::ensure!((0.0..=1.0).contains(&q), "--vfx-quality needs a number from 0 to 1, got {q}");
                a.vfx_quality = Some(q);
            }
            "--at" => a.at = val()?.split(',').map(|s| s.trim().parse()).collect::<Result<_, _>>()?,
            "--times" if a.cmd == "vfx-strip" => {
                a.strip.times = Some(val()?.split(',').map(|s| s.trim().parse::<f64>()).collect::<Result<_, _>>().context("--times needs seconds, such as 0,0.5,1")?)
            }
            "--cell" if a.cmd == "vfx-strip" => a.strip.cell = Some(vfxstrip::parse_cell(&val()?)?),
            "--cols" if a.cmd == "vfx-strip" => a.strip.cols = Some(val()?.parse()?),
            "--burst" if a.cmd == "vfx-strip" => a.strip.burst = Some(val()?.parse()?),
            "--origin" if a.cmd == "vfx-strip" => {
                let v = val()?;
                let (x, y) = v.split_once(',').context("--origin needs X,Y")?;
                a.strip.origin = Some((x.trim().parse()?, y.trim().parse()?));
            }
            "--with" if a.cmd == "vfx-strip" => {
                let v = crate::load::load::<crate::load::Json>(val()?.as_bytes()).context("--with needs a JSON map of params")?.0;
                a.strip.with = Some(v.as_object().cloned().context("--with needs a JSON map of params")?);
            }
            other if a.cmd == "vfx-strip" && a.filter.is_none() => a.filter = Some(other.into()),
            other if a.cmd == "replay" && a.input.is_none() => a.input = Some(other.into()),
            other if a.cmd == "test" && a.filter.is_none() => a.filter = Some(other.into()),
            other => bail!("unknown argument {other}\n{usage}"),
        }
    }
    anyhow::ensure!(!a.watch || a.net.is_some(), "--watch needs --net URL (the room to watch)");
    anyhow::ensure!(a.sandboxed || a.allow == sandbox::Allow::default(), "--allow is for --sandboxed runs");
    if replay_flag {
        anyhow::ensure!(a.net.is_none(), "--replay cannot be used with --net");
        a.cmd = "replay".into();
    }
    Ok(a)
}

/// `gay dump <game-dir>`: print, as one JSON object, what the engine
/// loads and passes for this game: the YS programs (`prelude`; `source`, the
/// game's files with the plugins line and the driver; `test_assert` and
/// `test_game` for test files), init's `env`, the `fonts` metrics handed to
/// the prelude and the `tick_rate`, for running a game outside the engine
/// (such as on the `ysc` binary).
fn dump(args: Args) -> Result<()> {
    let game = Game::open(&args.dir, args.seed.unwrap_or(1), Saves::default())?;
    if let Some(e) = &game.error {
        bail!("{e}");
    }
    let (texts, packages) = game::game_texts(&platform::Native, &args.dir)?;
    let pre = game::plugin_setup(&platform::Native, &args.dir, texts.iter().map(|(n, _)| n.as_str()), &packages).map_err(anyhow::Error::msg)?.line;
    let (body, _) = game::join_sources(1 + pre.lines().count() as i64, &texts);
    let (mut fonts, _) = fonts::metrics_of(game::game_fonts(&platform::Native, &args.dir), |p| std::fs::read(p));
    fonts::add_fallbacks(&mut fonts, &game.config.font_fallbacks);
    println!(
        "{}",
        json!({
            "prelude": format!("!ys-0\n{}=>: nil\n", game::PRELUDE),
            "source": format!("!ys-0\n{pre}{body}{}\n=>: nil\n", game::DRIVER),
            "test_assert": game::TEST_ASSERT,
            "test_game": testrun::TEST_GAME,
            "env": game.env(),
            "fonts": fonts,
            "lang": game.lang_arg(),
            "tick_rate": game.config.tick_rate,
        })
    );
    Ok(())
}

fn time_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
        % 2147483648
}

/// `--runtime ysc` anywhere on the command line, or `GAY_ENGINE_RUNTIME=ysc`,
/// is accepted and changes nothing: ysc is the only YS runtime (src/ys.rs).
/// `libys`, removed in 0.3.0, is an error that says so. The flag is taken
/// out of the arguments the commands see, so every command takes it.
fn take_runtime_flag() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let value = match args.iter().position(|a| a == "--runtime" || a.starts_with("--runtime=")) {
        Some(i) => match args[i].strip_prefix("--runtime=") {
            Some(v) => v.to_string(),
            None => args.get(i + 1).cloned().context("--runtime needs a value: ysc")?,
        },
        None => match std::env::var("GAY_ENGINE_RUNTIME") {
            Ok(v) if !v.is_empty() => v,
            _ => return Ok(()),
        },
    };
    check_runtime_name(&value)
}

fn check_runtime_name(value: &str) -> Result<()> {
    match value {
        "ysc" => Ok(()),
        "libys" => bail!("--runtime libys: {}", ys::LIBYS_REMOVED),
        _ => bail!("--runtime: unknown runtime {value:?} (the only one is ysc)"),
    }
}

/// Whether `a` is Finder's `-psn_0_12345` argument.
fn is_psn(a: &str) -> bool {
    a.strip_prefix("-psn_").is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit() || c == '_'))
}

/// The command line without `--runtime X` (see `take_runtime_flag`).
fn cli_args() -> std::vec::IntoIter<String> {
    let mut out = Vec::new();
    let mut it = std::env::args().enumerate();
    while let Some((i, a)) = it.next() {
        if a == "--runtime" {
            it.next();
        } else if cfg!(target_os = "macos") && i == 1 && is_psn(&a) {
            // Finder may still pass a process serial number to an app it
            // opens (the first time, after Gatekeeper asked): not ours.
        } else if !a.starts_with("--runtime=") {
            out.push(a);
        }
    }
    out.into_iter()
}

fn main() -> Result<()> {
    // A game a launcher started ends with it (src/launch.rs).
    launch::watch_parent();
    let _ = http::PACK_CHECK.set(runtime_packs::check);
    let _ = http::GAME_PACK.set(runtime_packs::keep_game);
    let _ = http::GAME_KEPT.set(runtime_packs::kept_answer);
    let _ = http::PICKED.set(dialogs::picked);
    // Every command that compiles the prelude (load, lint, LSP, doc) skips it.
    game::register_precompiled_prelude();
    // A script's arguments are its own: nothing here reads them.
    if std::env::args().nth(1).as_deref() == Some("script") {
        script::run(std::env::args().skip(2).collect());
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
        println!("gay-engine {}{rev} (scene/prefab format {}, recording format {})", version::VERSION, version::FILE_FORMAT, version::RECORDING_FORMAT);
        return Ok(());
    }
    if cli_args().nth(1).as_deref() == Some("bundle") {
        return bundle::run(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("secrets") {
        return secrets::cli(&cli_args().skip(2).collect::<Vec<_>>());
    }
    if cli_args().nth(1).as_deref() == Some("pkg") {
        return pkg::run(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("serve") {
        return net::serve(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("token") {
        return net::token(cli_args().skip(2));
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
        return notify::daemon(cli_args().skip(2));
    }
    if cli_args().nth(1).as_deref() == Some("bench") {
        return bench::run(cli_args().skip(2));
    }
    // A bundle made by `gay bundle` starts its game with no arguments.
    if cli_args().len() == 1
        && let Some(dir) = bundle::bundled_game() {
        let a = Args { cmd: "run".into(), dir, seed: None, record: None, input: None, out: None, ticks: None, at: vec![], state: None, saves: None, filter: None, mute: false, net: None, watch: false, players: 0, delay: None, netcode: None, relay: None, meta: Default::default(), editor: None, cmds: None, profile: false, history: None, locale: None, movie: Default::default(), vfx_quality: None, strip: Default::default(), prof: Default::default(), secrets: None, servers: vec![], sandboxed: false, allow: Default::default() };
        game::set_player_locales(game::system_locales());
        return run_window(a, true).inspect_err(|e| {
            if let Some(p) = crash::log_error(e) {
                eprintln!("crash log: {}", p.display());
            }
        });
    }
    let args = parse_args()?;
    game::set_mode(&args.cmd);
    http::set_server_overrides(args.servers.clone());
    // A recording plays back in the languages it was made in, since `tr`
    // text can reach the state. shot, movie, test and dump stay on the game's
    // default-locale unless told, so their output doesn't depend on the
    // machine.
    let recorded = match (&args.locale, args.cmd.as_str(), &args.input) {
        (None, "replay" | "shot" | "movie", Some(p)) => read_recording(p).ok().and_then(|r| r.locales),
        _ => None,
    };
    match (&args.locale, recorded, args.cmd.as_str()) {
        (Some(l), _, _) => game::set_player_locales(l.clone()),
        (None, Some(l), _) => game::set_player_locales(l),
        (None, None, "run" | "replay" | "edit") => game::set_player_locales(game::system_locales()),
        _ => {}
    }
    // The load-time lint (the correctness and shadow rules) runs beside the
    // load on its own thread: it prints when done, and shot and test wait
    // for it before they return.
    let lint = matches!(args.cmd.as_str(), "run" | "test" | "shot").then(|| {
        let dir = args.dir.clone();
        std::thread::Builder::new().name("load-lint".into()).stack_size(64 << 20).spawn(move || {
            for w in files::load_findings(&dir) {
                eprintln!("{w}");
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
            movie::run(&mut h, &out, &args.movie, args.input.is_some(), args.mute, &mut |_| {})
        }
        "dump" => dump(args),
        "vfx-strip" => {
            let name = args.filter.clone().context("vfx-strip needs a particle system name: gay vfx-strip <game-dir> <name> --out FILE.png")?;
            let out = args.out.clone().context("vfx-strip needs --out FILE.png")?;
            vfxstrip::run(&args.dir, &name, &out, &args.strip, args.seed, args.vfx_quality)
        }
        "test" => {
            let passed = testrun::run(&args.dir, args.filter.as_deref());
            wait_lint();
            if !passed? {
                std::process::exit(1);
            }
            Ok(())
        }
        other => bail!("unknown command {other}"),
    }
}

/// The editor game's folder for `gay edit`: `--editor DIR`, or the
/// editor built into the binary, written out to a temp folder named by a
/// hash of its files, with the user's own editor plugins
/// (`gay pkg add --editor`, src/pkg.rs `editor_root`) in its plugins/.
fn editor_dir(args: &Args) -> Result<PathBuf> {
    if let Some(d) = &args.editor {
        return Ok(d.clone());
    }
    let user = pkg::editor_root()
        .map(|r| {
            warn_user_editor_plugins(&r);
            user_editor_plugins(&r.join("plugins"))
        })
        .unwrap_or_default();
    let files: Vec<(String, &[u8])> = EDITOR_FILES.iter().map(|(n, t)| (n.to_string(), *t)).chain(user.iter().map(|(n, t)| (n.clone(), t.as_slice()))).collect();
    let dir = std::env::temp_dir().join(format!("gay-engine-editor-{:016x}", {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        files.hash(&mut h);
        h.finish()
    }));
    for (name, text) in &files {
        let p = dir.join(name);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        // Editors started at once (tests run in parallel) share the folder: a
        // file another one is loading is never truncated, only replaced
        // whole, and an unchanged one is left alone.
        if std::fs::read(&p).is_ok_and(|old| old == **text) {
            continue;
        }
        let tmp = p.with_file_name(format!(".{}.{}.tmp", p.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
        std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, &p).with_context(|| format!("writing {}", p.display()))?;
    }
    Ok(dir)
}

/// Say which of the user's editor plugins `gay pkg --editor` didn't
/// install, or that changed since it did: an editor plugin runs with the
/// editor's access to every folder it edits, so none loads unnoticed.
fn warn_user_editor_plugins(root: &Path) {
    let plugins = root.join("plugins");
    match pkg::packages_json(root) {
        Ok(serde_json::Value::Array(ps)) => {
            for p in ps {
                let name = p["name"].as_str().unwrap_or_default();
                match p["state"].as_str() {
                    Some("changed") => eprintln!("edit: editor plugin {} changed since it was installed (gay pkg verify --editor)", plugins.join(name).display()),
                    Some("local") => eprintln!("edit: editor plugin {} was not installed with gay pkg; loading it", plugins.join(name).display()),
                    _ => {}
                }
            }
        }
        Ok(_) => {}
        Err(e) => eprintln!("edit: editor plugins in {}: {e:#}", plugins.display()),
    }
}

/// The files of the user's editor plugins in `dir` (`<name>/...`), as
/// `plugins/<name>/<path>` for the editor's folder. One named like a plugin
/// the editor ships with is left out, with a warning.
fn user_editor_plugins(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(d: &Path, rel: &str, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        let mut es: Vec<_> = rd.flatten().collect();
        es.sort_by_key(|e| e.file_name());
        for e in es {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(t) = e.file_type() else { continue };
            if name.starts_with('.') || t.is_symlink() {
                continue;
            }
            let r = format!("{rel}/{name}");
            if t.is_dir() {
                walk(&e.path(), &r, out);
            } else if let Ok(bytes) = std::fs::read(e.path()) {
                out.push((r, bytes));
            }
        }
    }
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    let mut names: Vec<String> = rd.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for name in names {
        if !package::valid_name(&name) {
            continue;
        }
        let prefix = format!("plugins/{name}/");
        if EDITOR_FILES.iter().any(|(n, _)| n.starts_with(&prefix)) {
            eprintln!("edit: {} has the name of a plugin the editor ships with; left out", dir.join(&name).display());
            continue;
        }
        walk(&dir.join(&name), &format!("plugins/{name}"), &mut out);
    }
    out
}

/// The editor game (editor/main.ys, editor/src/*.ys and editor/assets/; see build.rs).
const EDITOR_FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/editor_files.rs"));

/// The folder `edit <dir>` edits (a new folder is made: the editor offers
/// to write a starter game in it).
fn edit_root(args: &Args) -> Result<PathBuf> {
    anyhow::ensure!(args.net.is_none(), "edit: no --net (editing is local)");
    let root = args.dir.clone();
    if !root.exists() {
        std::fs::create_dir_all(&root).with_context(|| format!("edit: making {}", root.display()))?;
        eprintln!("edit: made the new folder {}", root.display());
    }
    anyhow::ensure!(root.is_dir(), "edit: {} is not a folder", root.display());
    Ok(root)
}

/// Where `run` keeps a game's save slots: `<game>/saves/` while developing,
/// and the player's data folder for a bundled game (see save::user_dir), so
/// saves survive an update and a read-only install folder. Slots an older
/// bundle left in `game/saves/` are copied over the first time.
fn saves_dir(game: &Path, bundled: bool) -> PathBuf {
    let local = game.join("saves");
    if !(bundled || bundle::is_bundled_game(game)) {
        return local;
    }
    let Some(dir) = bundle_data_dir().map(|d| d.join("saves")) else {
        eprintln!("saves: no user data folder (HOME is not set); saving in {}", local.display());
        return local;
    };
    match save::adopt(&local, &dir) {
        Ok(0) => {}
        Ok(n) => eprintln!("saves: copied {n} slot(s) from {}", local.display()),
        Err(e) => eprintln!("saves: could not copy the old slots: {e:#}"),
    }
    eprintln!("saves: {}", dir.display());
    dir
}

/// This bundle's folder in the player's data folder (`<data>/<name>`, which
/// holds `saves/` and `crash.log`), or None when there is no data folder.
fn bundle_data_dir() -> Option<PathBuf> {
    save::user_dir(&bundle::bundled_name()?)?.parent().map(Path::to_path_buf)
}

/// The editor's save slots (its settings, such as zoom and high contrast)
/// in the user's data folder (`<data>/GAY Engine editor/saves`), or kept in
/// memory when there is none.
fn editor_saves() -> Result<Saves> {
    match save::user_dir("GAY Engine editor") {
        Some(dir) => Saves::open(&dir),
        None => Ok(Saves::default()),
    }
}

/// `run`, `replay`, `edit`, or a bundled game (`bundled`) in a window.
fn run_window(mut args: Args, bundled: bool) -> Result<()> {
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
    // game's folder (src/crash.rs).
    let is_bundle = edit_root.is_none() && (bundled || bundle::is_bundled_game(&args.dir));
    // A sandboxed game keeps what it writes in a folder of its own, by who
    // it is (src/sandbox.rs).
    let storage = if args.sandboxed {
        sandbox::set(args.allow.clone());
        let s = sandbox::Storage::for_game(&args.dir)?;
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
    crash::install(edit_root.as_deref().unwrap_or(&args.dir), &log_dir);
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
    let mut game = match &edit_root {
        Some(root) => Game::open_edit(&args.dir, root, seed, saves)?,
        None => Game::open_net(&args.dir, seed, saves, net_env)?,
    };
    if let Some(r) = &recording {
        r.check_scenes(&game);
        r.check_packs(&game);
        r.check_runtime(&game);
    }
    // The editor calls its sources too: its Blender import runs Blender
    // (crates/gay-blender). Its effects aren't recorded.
    if args.cmd == "edit" {
        game.sources.mode = plugin_sources::Mode::Live;
    }
    if args.cmd == "run" {
        game.files.access = files::Access::Write;
        // Only a run sends http requests (src/http.rs): replays bring the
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
        let backend = secrets::Backend::choose(if sandbox::denies("secrets") { Some("file") } else { args.secrets.as_deref() }).map_err(anyhow::Error::msg)?;
        game.http.public_only = sandbox::current().is_some_and(sandbox::Allow::public_only);
        game.use_secrets(secrets::file_for(&args.dir, bundle_data).map(|f| Box::new(secrets::Store::new(f, backend)) as Box<dyn http::SecretStore>));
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
    net::set_packs(package::game_packs(&game.dir, &game::wanted_plugins(&platform::Native, &game.dir).0));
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
            println!("[net] watching {} players, {how}", np.sync.players());
        } else if np.catching_up() {
            let how = if newcomer { "in" } else { "back" };
            println!("[net] {how} as player {}: catching up to tick {}", np.sync.me() + 1, np.catch_up);
        } else {
            println!("[net] go: player {} of {}, {} ticks of input delay{}", np.sync.me() + 1, np.sync.players(), np.sync.delay(),
                if np.sync.rollback() { ", rollback" } else { "" });
        }
        net_play = Some(np);
    }
    // A relay without a room: the game starts in the relay's lobby.
    // A sandboxed game goes online only when allowed.
    let relay = args.relay.clone().or_else(|| game.config.relay.clone().filter(|_| !sandbox::denies("net"))).filter(|_| args.net.is_none() && args.cmd == "run");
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
    crash::set_title(&game.config.title);
    println!("GAY Engine: {} (seed {seed}, {})", game.config.title, game.runtime_version());
    let record = match &args.record {
        Some(p) => {
            let mut f = std::fs::File::create(p)?;
            let mut head = json!({
                "format": version::RECORDING_FORMAT,
                "engine": version::VERSION,
                "runtime": game.runtime_version(),
                "seed": seed,
                "saves": start_saves,
                "scenes": game.scenes.hash(),
                "packs": package::game_packs(&game.dir, &game::wanted_plugins(&platform::Native, &game.dir).0),
                "locales": game::player_locales(),
            });
            if !game.net.is_null() {
                head["net"] = game.net.clone();
            }
            writeln!(f, "{head}")?;
            Some(f)
        }
        None => None,
    };
    let event_loop = event_loop(game.config.window_moves)?;
    let cursors = windowfx::Cursors::new(game.dir.join("assets"));
    let mut hosts = host::Hosts::new(seed);
    hosts.mute = args.cmd == "replay" || args.mute;
    // Replays and recordings wait for every answer, so hosted games advance
    // the same way each time; a plain run never stalls on a hosted game.
    hosts.wait = args.cmd == "replay" || args.record.is_some();
    if edit_root.is_some() {
        // An editor opens games in the folder it edits (game.files.root).
        hosts.root = game.files.root.clone();
    } else {
        hosts.game_dir = Some(game.dir.clone());
    }
    let instance = gpu::instance_for(game.config.looks.transparent);
    let window_moves = game.config.window_moves;
    let mut app = App {
        game,
        instance,
        win: None,
        input: Input::default(),
        gamepads: gamepad::Gamepads::open(),
        cursors,
        last: Instant::now(),
        acc: 0.0,
        dirty: true,
        again: false,
        again_last: None,
        wake_at: None,
        last_reload_check: Instant::now(),
        record,
        audio: if args.cmd == "replay" || args.mute { Audio::silent() } else { Audio::open(args.dir.join("assets")) },
        replay,
        reported_error: None,
        dev: Default::default(),
        screen: None,
        cfg_fullscreen: false,
        desk: desk::Desk::new(window_moves),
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
        launches: Default::default(),
        reported_draw: Default::default(),
        bundled,
        player_error: None,
        crashed: None,
        fatal: None,
        crash_test: crash::test_panic_tick(),
        crash_frames: 0,
        vfx_quality: args.vfx_quality,
    };
    app.game.history = args.history.or(app.game.config.history).unwrap_or(devtools::HISTORY).min(devtools::HISTORY);
    app.game.history_bytes = devtools::HISTORY_BYTES;
    app.dev_snapshot(None);
    event_loop.run_app(&mut app)?;
    if args.profile {
        let gpu = app.win.as_mut().map(|w| w.gpu.gpu_time_take(true));
        finish_profile(&mut app.game, &args.prof, gpu, &app.dev.frames)?;
    }
    match app.fatal.take() {
        // A panic was logged by the hook; an error (no window or GPU) is
        // logged here.
        Some(e) => {
            if let Some(p) = crash::log_error(&e) {
                eprintln!("crash log: {}", p.display());
            }
            Err(e)
        }
        None => Ok(()),
    }
}


/// A game running headless on recorded (or empty) input, for `shot` and
/// `movie`: one update per `step`, pixels on demand from `render`.
pub(crate) struct Headless {
    pub game: Game,
    gpu: gpu::Gpu,
    hosts: host::Hosts,
    /// Silent, but `movie` swaps in [`Audio::offline`] for its soundtrack.
    pub audio: Audio,
    size: (u32, u32),
    inputs: VecDeque<Value>,
    /// Each update's times (no frames: nothing is shown between them).
    pub frames: frames::FrameHistory,
}

impl Headless {
    /// Open the game in `args.dir` with the recording in `--input` (its seed,
    /// saves and net header), `--seed` and `--saves` on top.
    fn open(args: &Args) -> Result<Headless> {
        let recording = args.input.as_deref().map(read_recording).transpose()?;
        let (seed, mut saves, net_env, inputs) = match &recording {
            Some(r) => (r.seed, r.saves.clone(), r.net.clone(), r.inputs.clone()),
            None => (args.seed.unwrap_or(1), Saves::default(), Value::Null, VecDeque::new()),
        };
        let seed = args.seed.unwrap_or(seed);
        if let Some(d) = &args.saves {
            saves = Saves::memory(Saves::read_dir(d)?);
        }
        let mut game = Game::open_net(&args.dir, seed, saves, net_env)?;
        if let Some(r) = &recording {
            r.check_scenes(&game);
            r.check_packs(&game);
            game.recorded = true;
            game.sources.replaying();
            game.notify.replaying();
        }
        if args.profile {
            game.profile(true);
        }
        if args.prof.trace.is_some() {
            game.profile_trace(true);
        }
        // Pictures to compare draw every particle, whatever the game's config.
        Headless::with_game(game, inputs, args.vfx_quality.unwrap_or(1.0))
    }

    /// `game`, already open, on `inputs`, drawn at `vfx_quality` (a hosted
    /// game's `movie`: src/host.rs).
    pub(crate) fn with_game(mut game: Game, inputs: VecDeque<Value>, vfx_quality: f64) -> Result<Headless> {
        let instance = gpu::instance();
        let (mut gpu, _) = pollster::block_on(gpu::Gpu::new(&instance, None, None, packs::GameAssets::of(&game.dir)))?;
        // As a window does: init's meshes exist before tick 0 is drawn.
        for e in game.take_init_meshes() {
            gpu.mesh_effect(&e);
        }
        gpu.vfx_quality = vfx_quality;
        let size = (game.config.width, game.config.height);
        let mut hosts = host::Hosts::new(game.seed);
        hosts.game_dir = Some(game.dir.clone());
        hosts.mute = true;
        hosts.wait = true;
        let mut frames = frames::FrameHistory::default();
        frames.set_rate(game.config.tick_rate);
        Ok(Headless { game, gpu, hosts, audio: Audio::silent(), size, inputs, frames })
    }

    /// For `bench --gpu`: the game in `dir` on the recording `input`.
    pub(crate) fn for_bench(dir: &Path, input: Option<PathBuf>) -> Result<Headless> {
        let a = Args { cmd: "shot".into(), dir: dir.to_path_buf(), seed: None, record: None, input, out: None, ticks: None, at: vec![], state: None, saves: None, filter: None, mute: true, net: None, watch: false, players: 0, delay: None, netcode: None, relay: None, meta: Default::default(), editor: None, cmds: None, profile: false, history: None, locale: None, movie: Default::default(), vfx_quality: None, strip: Default::default(), prof: Default::default(), secrets: None, servers: vec![], sandboxed: false, allow: Default::default() };
        Headless::open(&a)
    }

    /// How many recorded inputs are left.
    pub fn left(&self) -> usize {
        self.inputs.len()
    }

    /// One update on the next recorded input (an empty one when they ran
    /// out). False, without updating, once the game has stopped on an error.
    pub fn step(&mut self) -> bool {
        let (game, hosts) = (&mut self.game, &mut self.hosts);
        if game.error.is_some() {
            return false;
        }
        let mut input = self.inputs.pop_front().unwrap_or_else(|| json!({}));
        // The rate may change (a tick-rate effect); recorded inputs carry their dt.
        let dt = if game.config.tick_rate == 0 { 0.0 } else { 1.0 / game.config.tick_rate as f64 };
        fill_input(&mut input, dt, game.tick);
        // Recorded input keeps the music it was recorded with; older
        // recordings and hand-written input get the update-time position.
        let music = self.audio.music_state(dt);
        if let (Some(m), Some(o)) = (music, input.as_object_mut())
            && !o.contains_key("music")
        {
            o.insert("music".into(), m.to_json());
        }
        let places = host_before(hosts, game, Some(&mut self.gpu), &mut input);
        answer_picks(game, Some(&mut self.gpu), self.size, &mut input, hosts);
        answer_fs(game, Some(&mut self.gpu), &mut input);
        game.answer_load(&mut input);
        game.answer_http(&mut input);
        answer_images(game, Some(&mut self.gpu), &input);
        game.answer_sources(&mut input);
        game.answer_notify(&mut input);
        if let Some(s) = input_screen(&input).filter(|_| game.config.resizable) {
            self.size = s; // a resizable game renders at the size its input saw
        }
        let started = Instant::now();
        let fx = game.update(&input);
        host_after(hosts, game, Some(&mut self.gpu), &input, &fx, &places);
        self.frames.set_rate(game.config.tick_rate);
        self.frames.tick(game.tick, started.elapsed().as_secs_f64() * 1000.0, game.ys_time.as_secs_f64() * 1000.0);
        // As a window does: a restart stops the voices, and `at` counts from the tick's nominal time.
        self.audio.game_started(game.starts);
        let rate = game.config.tick_rate;
        self.audio.set_tick((rate > 0).then(|| game.tick as f64 / f64::from(rate)));
        apply_effects(Some(&mut self.gpu), &fx, None, &mut self.audio, None, None, None, false);
        true
    }

    /// The game's picture now, at its logical size.
    pub fn render(&mut self) -> Result<image::RgbaImage> {
        self.render_scaled(1.0)
    }

    /// The game's picture now, drawn at `scale` times its logical size as a
    /// window that big would show it (`shot --scale`).
    pub fn render_scaled(&mut self, scale: f64) -> Result<image::RgbaImage> {
        if self.hosts.used {
            self.hosts.sync(&mut self.gpu);
        }
        for p in self.gpu.set_shaders(&self.hosts.shaders(&self.game.shaders)) {
            eprintln!("{p}");
        }
        self.gpu.set_particles(&self.hosts.particles(&self.game.particles));
        self.gpu.time = self.game.time();
        self.gpu.linear = self.game.config.linear;
        if let Some(p) = self.gpu.set_hdr(self.game.config.hdr) {
            eprintln!("{p}");
        }
        self.gpu.set_font_fallbacks(&self.game.config.font_fallbacks);
        let game = &self.game;
        let px = |n: u32| ((n as f64 * scale).round() as u32).max(1);
        let out = (px(self.size.0), px(self.size.1));
        // A see-through game's shot keeps its alpha (as straight alpha, as PNGs have it).
        self.gpu.transparent = game.config.looks.transparent;
        let mut img = self.gpu.render_to_image_at(self.size, out, game.config.background, game.view.nodes(), game.error.as_deref())?;
        if self.gpu.transparent {
            gpu::unpremultiply(&mut img);
        }
        Ok(img)
    }

    /// `--profile`'s table, after the run.
    fn print_profile(&mut self, opts: &profiler::Opts) -> Result<()> {
        let gpu = self.gpu.gpu_time_take(true);
        finish_profile(&mut self.game, opts, Some(gpu), &self.frames)
    }
}

/// Headless: run the game on recorded (or empty) input and save PNG frames.
fn shot(args: Args) -> Result<()> {
    let out = args.out.clone().context("shot needs --out FILE.png")?;
    let scale = args.movie.scale.unwrap_or(1.0);
    anyhow::ensure!(scale > 0.0 && scale.is_finite(), "--scale must be above 0");
    let mut h = Headless::open(&args)?;
    let ticks = args.ticks.unwrap_or(h.left() as u64);
    let save = |h: &mut Headless, path: &Path| -> Result<()> {
        h.render_scaled(scale)?.save(path)?;
        println!("saved {} (tick {})", path.display(), h.game.tick);
        Ok(())
    };
    let numbered = |t: u64| {
        let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("shot");
        out.with_file_name(format!("{stem}-{t:05}.png"))
    };
    let started = Instant::now();
    if args.at.contains(&0) {
        save(&mut h, &numbered(0))?;
    }
    for t in 1..=ticks {
        if !h.step() {
            break;
        }
        if args.at.contains(&t) {
            save(&mut h, &numbered(t))?;
        }
    }
    if let Some(e) = &h.game.error {
        eprintln!("{e}");
    }
    let el = started.elapsed();
    if h.game.tick > 0 {
        println!("{} updates in {:.2?} ({:.1} ms/update)", h.game.tick, el, el.as_secs_f64() * 1000.0 / h.game.tick as f64);
    }
    if let Some(p) = &args.state {
        std::fs::write(p, serde_json::to_string_pretty(h.game.state())?)?;
    }
    save(&mut h, &out)?;
    // After the last frame is drawn, so the GPU line counts it.
    if args.profile {
        h.print_profile(&args.prof)?;
    }
    // The picture shows the error; the exit code tells scripts it failed.
    if h.game.error.is_some() {
        bail!("the game stopped with the error above (tick {})", h.game.tick);
    }
    Ok(())
}

/// How many functions `--profile` lists.
const PROFILE_ROWS: usize = 30;

/// After a `--profile` run: print the table (and the GPU's line when a
/// window or GPU drew frames), the frame times and the memory, then write the files `opts` asks for.
fn finish_profile(
    game: &mut Game,
    opts: &profiler::Opts,
    gpu: Option<Option<(f64, u64)>>,
    frames: &frames::FrameHistory,
) -> Result<()> {
    let p = game.profile_take_all();
    eprint!("{}", profiler::table(&p.rows, p.ticks, PROFILE_ROWS));
    eprintln!("{}", game.history_line());
    if let Some(g) = gpu {
        eprintln!("{}", profiler::gpu_line(g));
    }
    eprintln!("{}", frames.line());
    let memory = memprof::section(game);
    eprint!("{}", memprof::text(&memory));
    if opts.any() {
        let mut report = profiler::report(profiler::ReportBase {
            runtime: game.runtime_version(),
            profile: &p,
            gpu,
        });
        report.insert("frames".into(), frames.report());
        report.insert("memory".into(), memory);
        profiler::write_files(opts, &game.config.title, &report, &p)?;
    }
    Ok(())
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    #[test]
    fn finder_psn_arguments() {
        assert!(is_psn("-psn_0_12345"));
        assert!(!is_psn("-psn_") && !is_psn("-psn_x") && !is_psn("--psn_0_1") && !is_psn("games/pong"));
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
    fn content_scale_range() {
        assert_eq!(content_scale(&json!(1.5)), Ok(1.5));
        assert_eq!(content_scale(&json!(2)), Ok(2.0));
        assert!(content_scale(&json!(0.25)).is_err());
        assert!(content_scale(&json!(5)).is_err());
        assert!(content_scale(&json!("big")).is_err());
    }

    #[test]
    fn run_with_replay_flag_parses_as_replay() {
        let args = parse_args_from(
            ["run", "games/pong", "--replay", "rec.jsonl"]
                .into_iter()
                .map(String::from),
        )
        .unwrap();
        assert_eq!(args.cmd, "replay");
        assert_eq!(args.dir, PathBuf::from("games/pong"));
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
    fn recording_reads_runtime_version() {
        let p = std::env::temp_dir().join(format!("gay_rec_rt_{}.jsonl", std::process::id()));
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
