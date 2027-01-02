//! The Elm-style contract between the engine and a YS game.
//!
//! A game folder contains `main.ys` defining:
//!   config()            -> map  (optional: title, width, height, tick-rate, background,
//!                                fullscreen, scale, resizable, zoom, engine, memory-limit)
//!   init(env)           -> state           (env has "seed", "engine", "platform", "mode", "width", "height", "saves", "data",
//!                                             "scenes", "prefabs", "animations",
//!                                             "tilesets", "particles", "vfx", "input"; "edit" for the editor)
//!   update(state input) -> state | fx(state effect...)
//!   view(state)         -> list of draw commands
//!
//! Input, the view and effects cross the boundary as JSON. The state stays in
//! the YS runtime between ticks (`engine-current` in driver.ys) and is only
//! fetched when the engine asks for it. The engine owns time, input,
//! randomness seeds, rendering and effects; the game is pure functions.

pub use crate::sources::{join_sources, strip_header, SourceMap};
use crate::input::{from_json_interned, from_json_object_interned, Input, YscKeyCache};
use crate::physics::{self, Physics};
use crate::platform::{Disk, Platform};
use crate::save::{self, Saves};
use crate::scenes::{self, Scenes};
use crate::view::View;
use crate::ys::{Ys, YsError};
use anyhow::{Context, Result};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use gay_ys_host::gay_ys::value::{to_json as ysc_to_json, Value as YscValue};

mod debug;
mod fuzz;
pub use fuzz::Rest;
mod open;
pub mod params;
mod plugins;
mod reload;
mod shadow_hint;
pub mod record_sound;
mod requests;
mod state;
mod tick;
pub use self::plugins::*;

/// `prelude/*.ys`, joined in file-name order by build.rs.
pub const PRELUDE: &str = include_str!(concat!(env!("OUT_DIR"), "/prelude.ys"));

/// The prelude as build/precompile.rs compiled it, for the two sources the
/// engine compiles it as (the load here and the lint's prelude.ys).
static PRELUDE_LOAD_PRE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/prelude_load.pre"));
static PRELUDE_LINT_PRE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/prelude_lint.pre"));

/// Hand the precompiled prelude to the YS front end (again does nothing), so
/// loading, reloading and linting a game don't compile the prelude again
/// (gay-ys-front `precompiled`).
pub fn register_precompiled_prelude() {
    gay_ys_host::gay_ys_front::precompiled::register(PRELUDE_LOAD_PRE);
    gay_ys_host::gay_ys_front::precompiled::register(PRELUDE_LINT_PRE);
}

/// The built-in plugins (`plugins/<name>/`, build/prelude.rs): (name, file,
/// text) for each one's `.ys` files and `plugin.yaml`. A game loads one when
/// its config's `requires:` names it (docs/plugins.md, "Built-in plugins").
pub const PACKAGES: &[(&str, &str, &str)] = include!(concat!(env!("OUT_DIR"), "/packages.rs"));
/// Their lint.yaml and lint/*.ys files, which the browser's Code tool reads
/// (web/engine/src/runtime.rs); the desktop reads them from `plugins/`.
pub const PACKAGES_LINT: &[(&str, &str, &str)] = include!(concat!(env!("OUT_DIR"), "/packages_lint.rs"));
pub const DRIVER: &str = include_str!("../driver.ys");
/// (file name, source, guide) for each prelude module, in file-name order
/// (build/prelude.rs; `gay doc` shows the guides).
pub const PRELUDE_DOCS: &[(&str, &str, Option<&str>)] = include!(concat!(env!("OUT_DIR"), "/prelude_docs.rs"));
/// expect/near/check, for `gay test` and the prelude tests.
pub const TEST_ASSERT: &str = include_str!("../test-assert.ys");

/// What a rollback frame keeps of the engine's side of a tick: everything
/// besides the YS state that the next update depends on (see `Game::snap`).
#[derive(Clone)]
struct Frame {
    tick: u64,
    physics: Physics,
    rate_override: Option<u32>,
    tick_rate: u32,
    locale_choice: Option<String>,
    videos: std::collections::BTreeMap<String, crate::videos::Clip>,
}

/// How many players a game with `seats: open` takes when `max-players`
/// doesn't say.
pub const DEFAULT_MAX_PLAYERS: u64 = 8;

/// The most `rollback-window` may say: a second at 60 ticks/s.
pub const MAX_ROLLBACK_WINDOW: u64 = 60;

#[derive(Debug, Clone)]
pub struct Config {
    pub title: String,
    /// The system's name for the game (`app-id`, or one made from the
    /// title): its notifications' sender on Windows (src/notify.rs).
    pub app_id: String,
    /// `id`: the game's full name, `<domain>/<name>` (a game package's
    /// signer and name to launchers; docs/sharing.md, "Game packages").
    pub id: Option<String>,
    /// `version`: the game's own version, for game packages.
    pub version: Option<String>,
    pub width: u32,
    pub height: u32,
    /// Logic ticks per second. 0 = turn-based: update runs only on input.
    pub tick_rate: u32,
    pub background: [f32; 4],
    /// Start in (borderless) fullscreen.
    pub fullscreen: bool,
    /// How the canvas fills the window: fit, integer or stretch.
    pub scale: crate::draw::Scaling,
    /// The logical size follows the window; width and height set the
    /// starting window (and, with integer scale, the least the game shows).
    pub resizable: bool,
    /// The window starts at width x height times this.
    pub zoom: f64,
    /// `zoom: auto`: the window starts at the biggest whole zoom that fits
    /// the screen (`zoom` is then 1, for when the screen isn't known).
    pub zoom_auto: bool,
    /// The relay whose lobby the game starts in (`--relay` wins).
    pub relay: Option<String>,
    /// `wake: [mouse-move]`: a turn-based game also updates when the mouse
    /// moves (once a frame at most) or a mouse button is let go. (`resize`
    /// is accepted too; a resize always wakes a resizable game.)
    pub wake_mouse: bool,
    /// `icon: name`: the window icon, `assets/<name>.png` (the browser's favicon).
    pub icon: Option<String>,
    /// How the window looks: see-through, framed, on top, clicked through.
    pub looks: crate::window_looks::Looks,
    /// `window-moves: true`: the game reads its windows from the start
    /// (input.windows), and on Linux runs through X11, where windows can be
    /// placed.
    pub window_moves: bool,
    /// `floating: true`: a small window above the others that places itself. `looks` and
    /// `window_moves` already say so; on Wayland it is a layer surface.
    pub floating: bool,
    /// `take: true`: a run keeps its inputs for the `take` effect (crates/gay/src/app/take.rs).
    pub take: bool,
    /// `filter: linear`: sprites and tilemaps draw smoothly (bilinear with
    /// mipmaps) unless a command says `filter: nearest`.
    pub linear: bool,
    /// `hdr: true`: frames are drawn in 16-bit float colour, so colours
    /// past white are kept until a post pass (or the screen) clamps them.
    pub hdr: bool,
    /// `http: [host ...]`: the hosts `http` effects may reach (crates/gay-http).
    /// Empty: requests are off.
    pub http: Vec<String>,
    /// `servers: {hall: "http://localhost:8787"}`, with `--server` overrides
    /// in place (crates/gay-http servers): `env.servers`. Their http(s) hosts are
    /// in `http` too.
    pub servers: serde_json::Map<String, Value>,
    /// `buses:` as written (null when left out): the audio buses, which the
    /// audio builds (crates/gay-formats/src/audio_buses.rs).
    pub buses: Value,
    /// `vfx-quality: 0.5`: the share of cosmetic particles drawn (0..1),
    /// when `--vfx-quality` doesn't say. Only pixels depend on it.
    pub vfx_quality: Option<f64>,
    /// `history: N`: how many states `run` keeps for time travel (0: none),
    /// when `--history` doesn't say. None: the engine's default.
    pub history: Option<usize>,
    /// The game may read `engine://performance.json` (gay_ys_host::record).
    pub performance_record: bool,
    /// `netcode: rollback`: online, run ahead on predicted inputs and
    /// re-run ticks when a guess was wrong (ysc, real-time games only);
    /// otherwise lockstep. See docs/multiplayer.md.
    pub rollback: bool,
    /// `rollback-window`: how many ticks a rollback game may run ahead of
    /// the inputs it has (net::ROLLBACK_WINDOW when not set).
    pub rollback_window: Option<u64>,
    /// `seats: open` (#485): online rooms take players in and let them go
    /// while the game plays, up to this many (`max-players`, 8 when not
    /// set). None: fixed seats, the default.
    pub open_seats: Option<usize>,
    /// `fonts` entries like `{name: mono, fallback: [huninn]}`: the fonts
    /// that draw what a font lacks (crates/gay-render/src/fonts.rs fallbacks).
    pub font_fallbacks: crate::fonts::Fallbacks,
}

impl Config {
    fn from_json(v: &Value) -> Config {
        Config::read(v, &mut Vec::new())
    }

    /// Read config() as returned, adding to `warn` what is wrong with a
    /// key's value. Unknown keys and wrong types are `config_keys::check`'s.
    fn read(v: &Value, warn: &mut Vec<String>) -> Config {
        use crate::config_keys::Zoom;
        // A value of the wrong type is left out (the default is used); `config_keys::check` says so.
        let (f, _) = crate::config_keys::read_game(v);
        let servers = crate::http::servers(v.get("servers"), server_overrides(), &mut |w| warn.push(w));
        let mut http = crate::http::host_list(v.get("http"), &mut |w| warn.push(w));
        http.extend(crate::http::server_hosts(&servers));
        let title = f.title.unwrap_or_else(|| "GAY Engine".to_string());
        let id = match v.get("id") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if crate::plugin_manifest::parse_id(s).is_ok() => Some(s.clone()),
            Some(other) => {
                warn.push(format!("id wants the game's full name, <domain>/<name> such as bogay.dev/farm (docs/sharing.md, \"Game packages\"), not {other}: ignored"));
                None
            }
        };
        let non_empty = |s: Option<String>| s.filter(|s| !s.is_empty());
        Config {
            app_id: crate::notify::app_id(v.get("app-id"), id.as_deref(), &title, &mut |w| warn.push(w)),
            id,
            version: f.version,
            title,
            width: f.width.unwrap_or(800) as u32,
            height: f.height.unwrap_or(600) as u32,
            tick_rate: f.tick_rate.unwrap_or(60) as u32,
            background: v.get("background").and_then(crate::draw::parse_color).unwrap_or([0.05, 0.05, 0.08, 1.0]),
            fullscreen: f.fullscreen.unwrap_or(false),
            scale: match f.scale {
                None => crate::draw::Scaling::Fit,
                Some(s) => crate::draw::Scaling::parse(&s).unwrap_or_else(|| {
                    warn.push(format!("unknown scale {s:?} (use fit, integer or stretch)"));
                    crate::draw::Scaling::Fit
                }),
            },
            resizable: f.resizable.unwrap_or(false),
            zoom: match f.zoom {
                Some(Zoom::Number(z)) if z > 0.0 => z,
                _ => 1.0,
            },
            zoom_auto: matches!(f.zoom, Some(Zoom::Auto(_))),
            relay: non_empty(f.relay),
            wake_mouse: wake_list(f.wake.as_deref().unwrap_or_default(), warn).contains(&"mouse-move"),
            icon: non_empty(f.icon),
            looks: crate::window_looks::Looks::of(v),
            window_moves: f.window_moves.unwrap_or(false) || f.floating.unwrap_or(false),
            floating: f.floating.unwrap_or(false),
            take: f.take.unwrap_or(false),
            http,
            servers,
            buses: v.get("buses").cloned().unwrap_or(Value::Null),
            vfx_quality: f.vfx_quality.filter(|q| q.is_finite()).map(|q| q.clamp(0.0, 1.0)),
            history: f.history.map(|n| n as usize),
            performance_record: f.performance_record.unwrap_or(false),
            rollback: match f.netcode.as_deref() {
                None | Some("lockstep") => false,
                Some("rollback") => true,
                Some(n) => {
                    warn.push(format!("unknown netcode {n:?} (use lockstep or rollback)"));
                    false
                }
            },
            rollback_window: f.rollback_window.map(|w| w.min(MAX_ROLLBACK_WINDOW)),
            open_seats: match f.seats.as_deref() {
                None | Some("fixed") => None,
                Some("open") => Some(f.max_players.unwrap_or(DEFAULT_MAX_PLAYERS).clamp(1, 16) as usize),
                Some(n) => {
                    warn.push(format!("unknown seats {n:?} (use fixed or open)"));
                    None
                }
            },
            font_fallbacks: crate::fonts::fallbacks(v.get("fonts"), warn),
            linear: match f.filter.as_deref() {
                None | Some("nearest") => false,
                Some("linear") => true,
                Some(f) => {
                    warn.push(format!("unknown filter {f:?} (use nearest or linear)"));
                    false
                }
            },
            hdr: f.hdr.unwrap_or(false),
        }
    }
}

/// Set the memory limit for game code (`gay_ys::mem`): `mb` from a game's
/// config `memory-limit`, or the default. A run, an editor, a hosted game
/// and a bundle each have one game per process, so the limit is that
/// game's (plus the engine's own heap, which is small beside a runaway).
pub fn set_memory_limit(mb: Option<usize>) {
    let mb = mb.unwrap_or(gay_ys_host::MEMORY_LIMIT_MB);
    gay_ys_host::gay_ys::mem::set_limit(Some(mb << 20));
}

/// Config `memory-limit` (MB): a game that needs more than the default.
/// Only where the engine set a limit (not in tests). A bad value is
/// added to `warn`.
fn apply_memory_limit(v: &Value, warn: &mut Vec<String>) {
    if gay_ys_host::gay_ys::mem::limit().is_none() {
        return;
    }
    let mb = match v.get("memory-limit") {
        None | Some(Value::Null) => None,
        Some(n) => match n.as_u64().filter(|&n| n > 0 && n <= 1 << 30) {
            Some(n) => Some(n as usize),
            None => {
                // A value of the wrong type is config_keys::check's warning.
                if n.is_u64() {
                    warn.push(format!("memory-limit wants a whole number of MB, more than 0: {n}"));
                }
                None
            }
        },
    };
    set_memory_limit(mb);
}

/// The names in config `wake`, adding the unknown ones to `warn`.
fn wake_list<'a>(names: &'a [String], warn: &mut Vec<String>) -> Vec<&'a str> {
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    for n in &names {
        if !matches!(*n, "mouse-move" | "resize") {
            warn.push(format!("unknown wake {n:?} (use mouse-move or resize)"));
        }
    }
    names
}

/// `{"locale": code-or-null}`, from `set-locale` (76-lang.ys).
pub fn is_locale_effect(e: &Value) -> bool {
    e.as_object().is_some_and(|m| m.len() == 1 && m.get("locale").is_some_and(|v| v.is_string() || v.is_null()))
}

/// How this process runs games, for `env.mode` (#490): "run" (`run`,
/// `edit`, a bundle, the browser), "replay", "shot" (`shot`, `movie`,
/// `vfx-strip`, `dump`) or "test". A game that reads the outside world
/// through a plugin can use recorded data instead when it isn't "run".
static MODE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// The `env.mode` for a command (see `MODE`).
pub fn mode_of(cmd: &str) -> &'static str {
    match cmd {
        "replay" => "replay",
        "shot" | "movie" | "vfx-strip" | "dump" => "shot",
        "test" | "fuzz" => "test",
        _ => "run",
    }
}

/// Set `env.mode` for every game this process opens; the first call wins.
pub fn set_mode(cmd: &str) {
    let _ = MODE.set(mode_of(cmd));
}

pub fn mode() -> &'static str {
    MODE.get().copied().unwrap_or("run")
}

static PLAYER_LOCALES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// The player's languages, best first, for every game this process opens:
/// `--locale`, else the ones a recording was made with (`replay`, `shot
/// --input`), else the system's (`run`, `replay` of an older recording,
/// `edit`). Unset (`shot`, `test`, `dump`) games use config's default-locale,
/// so pictures don't depend on the machine.
pub fn set_player_locales(locales: Vec<String>) {
    let _ = PLAYER_LOCALES.set(locales);
}

pub fn player_locales() -> Vec<String> {
    PLAYER_LOCALES.get().cloned().unwrap_or_default()
}

static PLAYED_ON: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// What `env.platform` says in every game this process opens, to play a recording made on another
/// platform: "web" for one from a page. A name it doesn't know is left out.
pub fn set_played_on(platform: &str) {
    if let Some(p) = ["desktop", "web"].into_iter().find(|p| *p == platform) {
        let _ = PLAYED_ON.set(p);
    }
}

/// See [`set_played_on`]; None when nothing was set.
pub fn played_on() -> Option<&'static str> {
    PLAYED_ON.get().copied()
}

static SERVER_OVERRIDES: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();

/// The `--server NAME=URL` flags of this process, for every game it opens
/// (any command that opens a game takes them). A process-wide setting like
/// the mode and the locales above: it is read where config() is, which has
/// no platform or http to carry it, and the tools that open games on
/// [`Native`](crate::platform::Native) (a unit struct) honour it too.
pub fn set_server_overrides(o: Vec<(String, String)>) {
    let _ = SERVER_OVERRIDES.set(o);
}

/// The overrides set by [`set_server_overrides`] (none by default).
pub fn server_overrides() -> &'static [(String, String)] {
    SERVER_OVERRIDES.get().map(Vec::as_slice).unwrap_or(&[])
}

static START_PARAMS: std::sync::Mutex<Option<serde_json::Map<String, Value>>> = std::sync::Mutex::new(None);

/// The `--param NAME=VALUE` flags of this process ([`params::read`]), or those a recording was made
/// with: what the games opened from now on see as `env.params`.
pub fn set_start_params(p: serde_json::Map<String, Value>) {
    *START_PARAMS.lock().unwrap_or_else(|e| e.into_inner()) = Some(p);
}

/// The system's languages, best first, as BCP 47 codes ("zh-TW"): LANGUAGE
/// (a `:` list), then LC_ALL, LC_MESSAGES and LANG ("zh_TW.UTF-8"); "C" and
/// "POSIX" are none. (Windows and macOS keep theirs elsewhere; on them
/// `--locale` or the game's own setting has to say.)
pub fn system_locales() -> Vec<String> {
    let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let mut out: Vec<String> = Vec::new();
    // LANGUAGE only counts when a locale is set at all (as gettext does).
    let main = get("LC_ALL").or_else(|| get("LC_MESSAGES")).or_else(|| get("LANG"));
    let list = main.is_some().then(|| get("LANGUAGE")).flatten();
    for raw in list.iter().flat_map(|l| l.split(':')).map(str::to_string).chain(main) {
        if let Some(code) = posix_to_bcp47(&raw)
            && !out.contains(&code)
        {
            out.push(code);
        }
    }
    out
}

/// "zh_TW.UTF-8" -> "zh-TW", "en_US@euro" -> "en-US"; "C", "POSIX" -> None.
fn posix_to_bcp47(raw: &str) -> Option<String> {
    let base = raw.split(['.', '@']).next()?.trim();
    if base.is_empty() || base == "C" || base == "POSIX" {
        return None;
    }
    Some(base.replace('_', "-"))
}

/// The files `refresh_particles` reads.
const PARTICLE_KINDS: [&str; 3] = ["particles", "animations", "vfx"];

/// Print the warnings `vfx-check` found in effect files (`{name [messages]}`).
fn print_vfx_warnings(warnings: &Value) {
    for (name, list) in warnings.as_object().into_iter().flatten() {
        for w in list.as_array().into_iter().flatten().filter_map(Value::as_str) {
            crate::note!("warning: vfx/{name}.yaml: {}", w.strip_prefix("warning: ").unwrap_or(w));
        }
    }
}

/// Print the warnings `particle-registry` found in particle files (unknown
/// keys, which the systems ignore) and take them out of the registry.
fn print_particle_warnings(registry: &mut Value) {
    let Some(m) = registry.as_object_mut() else { return };
    for (name, sys) in m.iter_mut() {
        let Some(list) = sys.as_object_mut().and_then(|o| o.remove("warnings")) else { continue };
        for w in list.as_array().into_iter().flatten().filter_map(Value::as_str) {
            let w = w.strip_prefix("warning: ").unwrap_or(w);
            crate::note!("warning: particles/{name}.yaml: {w}");
        }
    }
}

/// The rate a `{"tick-rate" n}` effect asks for, if it is one.
pub fn tick_rate_effect(e: &Value) -> Option<Option<u32>> {
    let n = e.get("tick-rate")?;
    Some(n.as_f64().filter(|n| *n >= 0.0 && n.fract() == 0.0 && *n <= 1000.0).map(|n| n as u32))
}

pub struct Game {
    ys: Ys,
    /// The machine's side: the game's files, the clock, how `http` requests
    /// go out, where saves go (crates/gay-core/src/platform.rs). The core reads no files
    /// and reads no clock itself.
    platform: Box<dyn Platform>,
    ysc_keys: YscKeyCache,
    pub dir: PathBuf,
    /// The game's plugins (folder names), from the last load.
    plugins: Vec<String>,
    /// The built-in plugins the game loaded (`requires:`), from the last load.
    packages: Vec<String>,
    /// Config `assets: {override: ...}`: package files the game replaces
    /// (crates/gay-core/src/pack_override.rs), from the last config().
    pack_overrides: crate::pack_override::Overrides,
    /// The game's source files and plugin manifests and their modification
    /// times when last loaded (see `watched`), to notice edits for hot reload.
    stamp: Vec<(PathBuf, Option<SystemTime>)>,
    /// The same for the files `env.data` is read from.
    data_stamp: Vec<(PathBuf, Option<SystemTime>)>,
    /// Why the last changed data file couldn't be read; the game waits for a
    /// good one and keeps the data it had.
    data_error: Option<String>,
    /// `env.data` changed since `init` last saw it: the next good reload runs
    /// init again, however the change came in.
    data_changed: bool,
    /// The stamp of the last load that compiled, to tell which files an
    /// error without a line number may be in.
    good_stamp: Vec<(PathBuf, Option<SystemTime>)>,
    /// Where each game file sits in the source of the last load that
    /// compiled, to name the file and line of an error during a tick.
    source_map: SourceMap,
    /// Per-file definitions and `init` shape from the last successful load (ysc only).
    file_defs: HashMap<String, gay_ys_host::FileDefs>,
    init_shape: Option<gay_ys_host::InitShape>,
    /// `--profile` is on (ysc), and the rows a full restart's old runtime
    /// counted, added to the next `profile_take`.
    profiling: bool,
    profile_kept: Option<crate::profiler::Profile>,
    /// The tick the profile counts from (since it started or was taken).
    profile_tick: u64,
    pub config: Config,
    /// What config() returned, as it returned it (start-only keys as the
    /// game started).
    pub raw_config: Value,
    /// The first config() this game loaded: start-only keys keep its values.
    first_config: Option<Value>,
    /// The config warnings already printed.
    config_warned: std::collections::HashSet<String>,
    /// Scene and prefab files that init sees in place of the ones on disk:
    /// `{"scenes": {name: scene}, "prefabs": {name: prefab}}` or null.
    pub scene_overrides: Value,
    /// What init sees as `env.params` (params.rs).
    pub params: serde_json::Map<String, Value>,
    /// The step time limit set by `set_time_limit`, kept over a new runtime.
    time_limit: Option<f64>,
    /// The state as last fetched from YS; None when it is stale or unknown.
    state_cache: Option<Value>,
    /// init() has produced a state (so a hot reload keeps it).
    has_state: bool,
    /// How many states to keep inside YS for time travel (0: none). When
    /// set, each update keeps its new state; `last_kept` is its id.
    pub history: usize,
    /// Optional byte budget for `engine-kept` on ysc (0: no byte cap).
    pub history_bytes: usize,
    /// The memory profiler's samples (crates/gay-core/src/memprof.rs), taken after updates
    /// while it is on.
    pub mem: crate::memprof::Watch,
    /// Ids of the kept states, oldest first.
    kept: VecDeque<u64>,
    /// Per kept state, the bytes it retains on top of the one kept before it
    /// (structure it shares costs nothing). Measured only with a byte cap on
    /// ysc; the first entry is not used, `kept_base` stands for it.
    kept_growth: VecDeque<usize>,
    /// Bytes of one whole kept state, re-measured from `base_due` on.
    kept_base: usize,
    /// The first id whose keep walks a whole state again (`measure_growth`).
    base_due: u64,
    /// Measure the growth of every Nth keep (adapts to how long a measure took).
    measure_every: u64,
    /// Keeps since the last measure, and the growth it found: the estimate for
    /// the keeps in between.
    measure_skipped: u64,
    last_growth: usize,
    /// What the last update spent on the history in the engine (measuring and
    /// trimming), and the total since `profile(true)` or start.
    pub hist_time: Duration,
    pub hist_total: Duration,
    next_keep: u64,
    pub last_kept: Option<u64>,
    pub view: View,
    /// Shaders registered by `defshader`: {name: {wgsl, params}}.
    pub shaders: Value,
    /// The particle systems for the renderer: particles/ through the
    /// prelude's `particle-registry` (see `refresh_particles`).
    pub particles: Value,
    /// What `particles` was made from: {"particles" .., "animations" ..}.
    particles_from: Value,
    /// particles/ and animations/ changes that reached the game as
    /// input.scene-edit (an editor's live edits), since it started.
    particle_edits: Value,
    /// A YS error that has paused the game until the source is fixed.
    pub error: Option<String>,
    pub tick: u64,
    pub seed: u64,
    /// Save slots, passed to init as env.saves and changed by `save` effects.
    pub saves: Saves,
    /// `data/*.json` and `data/*.yaml`, passed to init as env.data.
    pub data: Map<String, Value>,
    /// `scenes/*.yaml`, `prefabs/*.yaml`, `animations/*.yaml`,
    /// `tilesets/*.yaml` and `particles/*.yaml`, passed to init as env.scenes,
    /// env.prefabs, env.animations, env.tilesets and env.particles (see src/scenes.rs).
    pub scenes: Scenes,
    scenes_stamp: Vec<(PathBuf, Option<SystemTime>, u64)>,
    /// The error came from a scene file (so fixing the file clears it).
    scene_error: bool,
    /// Scene files changed since the game last saw them: the next update's
    /// input.scene-edit.
    scene_edit: Option<Value>,
    /// How long the last init/update/view call spent inside the YS runtime.
    pub ys_time: Duration,
    /// Online play: `{"me": n, "players": n}`, passed to init as env.net.
    /// Null for a local game.
    pub net: Value,
    /// Online: the log of ticks from before we rejoined is replaying, so
    /// settled effects that reach outside the game (`http`) must not go out
    /// again. Set by the caller.
    pub catching_up: bool,
    /// The relay's lobby, passed to init as env.lobby (see net::Lobby::env).
    /// Null without a relay.
    pub lobby: Value,
    /// The Rapier world that `physics` effects build (see crates/gay-physics).
    pub physics: Physics,
    /// Physics snapshots that go with the kept states, for time travel.
    physics_history: physics::History,
    /// The game's `video` effects (crates/gay-core/src/videos.rs, #908): played on
    /// the tick clock, their state in input.videos, their pictures from
    /// the plugin that draws them.
    pub videos: crate::videos::Videos,
    /// The videos as they were at each kept state (time travel, rollback).
    videos_history: std::collections::BTreeMap<u64, std::collections::BTreeMap<String, crate::videos::Clip>>,
    /// The videos kept with `keep_as` (a hosted game's Play/Stop).
    videos_kept_as: HashMap<u64, std::collections::BTreeMap<String, crate::videos::Clip>>,
    /// Rollback frames by id: what `snap` keeps of the engine's side (the
    /// YS state is kept in driver.ys `engine-frames` under the same id).
    frames: HashMap<u64, Frame>,
    /// The last update's `pick` effects, answered in the next input as
    /// input.picks (see `answer_picks` in main.rs and draw::pick_view).
    pub picks: Vec<Value>,
    /// The tick rate a `tick-rate` effect set, which outlasts a hot reload
    /// (until the next init); `config_rate` is the one config() gives.
    rate_override: Option<u32>,
    config_rate: u32,
    /// init's `game` effects (hosted games, crates/gay/src/host.rs), for the engine to
    /// carry out before the next update.
    pub init_games: Vec<Value>,
    /// init's effects that nothing takes earlier (`volume`, `title`, `window`,
    /// ...), put before the first update's effects.
    init_late: Vec<Value>,
    /// init's `update-again` and `wake-in` effects, for the window to
    /// schedule the first update of a turn-based game by (#477, #492).
    pub init_wake: Vec<Value>,
    /// On a browser page: init's `source`, `video` and `notify` effects, for it to carry out (`Platform::page`).
    pub init_page: Vec<Value>,
    /// How many times init has run: a restart stops the game's sound voices.
    pub starts: u64,
    /// The language a `locale` effect chose (`set-locale`), ahead of the
    /// player's system languages; it outlasts a hot reload and a restart,
    /// like the volume.
    locale_choice: Option<String>,
    /// engine-lang was set since the prelude last loaded.
    lang_set: bool,
    /// The folder `fs` effects work in (see crates/gay-core/src/files.rs). Read-only until
    /// `run` or `edit` makes it writable.
    pub files: crate::files::Files,
    /// The last update's (or init's) `fs` effects, answered in the next
    /// input as input.fs (see `answer_fs`).
    pub fs_requests: Vec<Value>,
    /// Slots the last update's (or init's) `load` effects asked for,
    /// answered in the next input as input.load (see `answer_load`).
    load_requests: Vec<String>,
    /// Watched files that changed (see Files::poll_watches), for the next
    /// input's fs.
    fs_events: Map<String, Value>,
    /// The buses being recorded: request id -> the path to write (game/record_sound.rs).
    recordings: std::collections::BTreeMap<String, String>,
    /// An answered `fs` request changed a file under assets/ (the editor
    /// sliced a sheet, a game wrote a mesh): the renderer should reload
    /// these (paths in its folder: its own `assets/...`, and a hosted
    /// game's, app/effects.rs `written_assets`).
    pub assets_written: Vec<String>,
    /// The game's `http` requests (crates/gay-http): sent only when `http.live`
    /// (an interactive run), answered in a later input as input.http.
    pub http: crate::http::Http,
    /// The game's `source` effects (crates/gay-core/src/plugin_sources.rs, #490): called
    /// only when `sources.mode` is live (an interactive run), answered in a
    /// later input as input.sources.
    pub sources: crate::plugin_sources::Sources,
    /// The game's `notify` effects (src/notify.rs): system notifications,
    /// shown only when `notify.mode` is live; `ask` is answered in a later
    /// input as input.notify.
    pub notify: crate::notify::Notify,
    /// The save and open dialogs of `fs` `save-as`, `offer` and `open-file`
    /// (src/dialogs.rs), whose answers come in a later input's fs.
    dialogs: crate::dialogs::Dialogs,
    /// An interactive run with no data folder: its secrets last until the
    /// game closes (said once, at the first `secret` effect).
    secrets_in_memory: bool,
    /// `secret` effects from init, kept once the run turns live.
    init_secrets: Vec<Value>,
    /// The inputs come from a recording (`replay`, `shot --input`), which
    /// brings the dialogs' answers: no note that a request waits unanswered.
    pub recorded: bool,
    /// `gay edit <dir>`: `{"dir": "<dir>"}` (with `"server-app"
    /// {"main" ..}` for a gay-server app's folder, `"offers"` with editor
    /// plugins to install, `EditorFs::offers`), passed to init as
    /// env.edit. Null otherwise.
    pub edit: Value,
}

/// A call into the YS runtime: a program to evaluate, or a global function
/// (the driver's) with its arguments.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Eval(String),
    Fn(&'static str, Vec<Value>),
}

fn stamp(disk: &dyn Disk, files: &[PathBuf]) -> Vec<(PathBuf, Option<SystemTime>)> {
    files.iter().map(|p| (p.clone(), disk.meta(p).and_then(|m| m.modified))).collect()
}

/// What an incremental hot reload on ysc did (see `try_incremental_reload`).
enum Incremental {
    /// Handled in place; true when something changed.
    Done(bool),
    /// Compile the whole game again, keeping the state.
    Reload,
    /// Start over in a new runtime (a macro changed).
    Restart,
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_state;
#[cfg(test)]
mod tests_private;
#[cfg(test)]
mod tests_kernel;
#[cfg(test)]
mod bench;
#[cfg(test)]
mod view_draw;
