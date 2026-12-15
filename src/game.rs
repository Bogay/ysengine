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

/// `src/prelude/*.ys`, joined in file-name order by build.rs.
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
pub const DRIVER: &str = include_str!("driver.ys");
/// (file name, source, guide) for each prelude module, in file-name order
/// (build/prelude.rs; `gay doc` shows the guides).
pub const PRELUDE_DOCS: &[(&str, &str, Option<&str>)] = include!(concat!(env!("OUT_DIR"), "/prelude_docs.rs"));
/// expect/near/check, for `gay test` and the prelude tests.
pub const TEST_ASSERT: &str = include_str!("test-assert.ys");

/// What a rollback frame keeps of the engine's side of a tick: everything
/// besides the YS state that the next update depends on (see `Game::snap`).
#[derive(Clone)]
struct Frame {
    tick: u64,
    physics: Physics,
    rate_override: Option<u32>,
    tick_rate: u32,
    locale_choice: Option<String>,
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
    /// title): its notifications' sender on Windows (src/notify/).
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
    /// `icon: name`: the window icon, assets/<name>.png (the browser's favicon).
    pub icon: Option<String>,
    /// How the window looks: see-through, framed, on top, clicked through.
    pub looks: crate::window_looks::Looks,
    /// `window-moves: true`: the game reads its windows from the start
    /// (input.windows), and on Linux runs through X11, where windows can be
    /// placed.
    pub window_moves: bool,
    /// `filter: linear`: sprites and tilemaps draw smoothly (bilinear with
    /// mipmaps) unless a command says `filter: nearest`.
    pub linear: bool,
    /// `hdr: true`: frames are drawn in 16-bit float colour, so colours
    /// past white are kept until a post pass (or the screen) clamps them.
    pub hdr: bool,
    /// `http: [host ...]`: the hosts `http` effects may reach (src/http.rs).
    /// Empty: requests are off.
    pub http: Vec<String>,
    /// `servers: {hall: "http://localhost:8787"}`, with `--server` overrides
    /// in place (src/http.rs servers): `env.servers`. Their http(s) hosts are
    /// in `http` too.
    pub servers: serde_json::Map<String, Value>,
    /// `vfx-quality: 0.5`: the share of cosmetic particles drawn (0..1),
    /// when `--vfx-quality` doesn't say. Only pixels depend on it.
    pub vfx_quality: Option<f64>,
    /// `history: N`: how many states `run` keeps for time travel (0: none),
    /// when `--history` doesn't say. None: the engine's default.
    pub history: Option<usize>,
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
    /// that draw what a font lacks (src/fonts.rs fallbacks).
    pub font_fallbacks: crate::fonts::Fallbacks,
}

impl Config {
    fn from_json(v: &Value) -> Config {
        Config::read(v, &mut Vec::new())
    }

    /// Read config() as returned, adding to `warn` what is wrong with a
    /// key's value. Unknown keys and wrong types are `config_keys::check`'s.
    fn read(v: &Value, warn: &mut Vec<String>) -> Config {
        let num = |k: &str, d: u64| v.get(k).and_then(Value::as_u64).unwrap_or(d);
        let servers = crate::http::servers(v.get("servers"), crate::http::server_overrides(), &mut |w| warn.push(w));
        let mut http = crate::http::host_list(v.get("http"), &mut |w| warn.push(w));
        http.extend(crate::http::server_hosts(&servers));
        let title = v.get("title").and_then(Value::as_str).unwrap_or("GAY Engine");
        let id = match v.get("id") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if crate::plugin_manifest::parse_id(s).is_ok() => Some(s.clone()),
            Some(other) => {
                warn.push(format!("id wants the game's full name, <domain>/<name> such as bogay.dev/farm (docs/sharing.md, \"Game packages\"), not {other}: ignored"));
                None
            }
        };
        Config {
            app_id: crate::notify::app_id(v.get("app-id"), id.as_deref(), title, &mut |w| warn.push(w)),
            id,
            version: v.get("version").and_then(Value::as_str).map(str::to_string),
            title: title.to_string(),
            width: num("width", 800) as u32,
            height: num("height", 600) as u32,
            tick_rate: num("tick-rate", 60) as u32,
            background: v
                .get("background")
                .and_then(crate::draw::parse_color)
                .unwrap_or([0.05, 0.05, 0.08, 1.0]),
            fullscreen: v.get("fullscreen").and_then(Value::as_bool).unwrap_or(false),
            scale: match v.get("scale").and_then(Value::as_str) {
                None => crate::draw::Scaling::Fit,
                Some(s) => crate::draw::Scaling::parse(s).unwrap_or_else(|| {
                    warn.push(format!("unknown scale {s:?} (use fit, integer or stretch)"));
                    crate::draw::Scaling::Fit
                }),
            },
            resizable: v.get("resizable").and_then(Value::as_bool).unwrap_or(false),
            zoom: v.get("zoom").and_then(Value::as_f64).filter(|z| *z > 0.0).unwrap_or(1.0),
            zoom_auto: v.get("zoom").and_then(Value::as_str) == Some("auto"),
            relay: v.get("relay").and_then(Value::as_str).filter(|r| !r.is_empty()).map(str::to_string),
            wake_mouse: wake_list(v.get("wake"), warn).contains(&"mouse-move"),
            icon: v.get("icon").and_then(Value::as_str).filter(|n| !n.is_empty()).map(str::to_string),
            looks: crate::window_looks::Looks::of(v),
            window_moves: v.get("window-moves").and_then(Value::as_bool).unwrap_or(false),
            http,
            servers,
            vfx_quality: v.get("vfx-quality").and_then(Value::as_f64).filter(|q| q.is_finite()).map(|q| q.clamp(0.0, 1.0)),
            history: v.get("history").and_then(Value::as_u64).map(|n| n as usize),
            rollback: match v.get("netcode").and_then(Value::as_str) {
                None | Some("lockstep") => false,
                Some("rollback") => true,
                Some(n) => {
                    warn.push(format!("unknown netcode {n:?} (use lockstep or rollback)"));
                    false
                }
            },
            rollback_window: v.get("rollback-window").and_then(Value::as_u64).map(|w| w.min(MAX_ROLLBACK_WINDOW)),
            open_seats: match v.get("seats").and_then(Value::as_str) {
                None | Some("fixed") => None,
                Some("open") => Some(v.get("max-players").and_then(Value::as_u64).unwrap_or(DEFAULT_MAX_PLAYERS).clamp(1, 16) as usize),
                Some(n) => {
                    warn.push(format!("unknown seats {n:?} (use fixed or open)"));
                    None
                }
            },
            font_fallbacks: crate::fonts::fallbacks(v.get("fonts"), warn),
            linear: match v.get("filter") {
                None | Some(Value::Null) => false,
                Some(f) => match f.as_str() {
                    Some("nearest") => false,
                    Some("linear") => true,
                    Some(f) => {
                        warn.push(format!("unknown filter {f:?} (use nearest or linear)"));
                        false
                    }
                    None => false,
                },
            },
            hdr: v.get("hdr").and_then(Value::as_bool).unwrap_or(false),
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
fn wake_list<'a>(v: Option<&'a Value>, warn: &mut Vec<String>) -> Vec<&'a str> {
    let names: Vec<&str> = v.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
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

/// The `env.mode` for a command (see [`MODE`]).
pub fn mode_of(cmd: &str) -> &'static str {
    match cmd {
        "replay" => "replay",
        "shot" | "movie" | "vfx-strip" | "dump" => "shot",
        "test" => "test",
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
            eprintln!("warning: vfx/{name}.yaml: {}", w.strip_prefix("warning: ").unwrap_or(w));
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
            eprintln!("warning: particles/{name}.yaml: {w}");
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
    /// go out, where saves go (src/platform.rs). The core reads no files
    /// and reads no clock itself.
    platform: Box<dyn Platform>,
    ysc_keys: YscKeyCache,
    pub dir: PathBuf,
    /// The game's plugins (folder names), from the last load.
    plugins: Vec<String>,
    /// The built-in plugins the game loaded (`requires:`), from the last load.
    packages: Vec<String>,
    /// Config `assets: {override: ...}`: package files the game replaces
    /// (src/pack_override.rs), from the last config().
    pack_overrides: crate::pack_override::Overrides,
    /// The game's source files and plugin manifests and their modification
    /// times when last loaded (see `watched`), to notice edits for hot reload.
    stamp: Vec<(PathBuf, Option<SystemTime>)>,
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
    /// The memory profiler's samples (src/memprof.rs), taken after updates
    /// while it is on.
    pub mem: crate::memprof::Watch,
    /// Ids of the kept states, oldest first.
    kept: VecDeque<u64>,
    /// Per kept state, the bytes it retains on top of the one kept before it
    /// (structure it shares costs nothing). Measured only with a byte cap on
    /// ysc; the first entry is not used, `kept_base` stands for it.
    kept_growth: VecDeque<usize>,
    /// Bytes of one whole kept state, re-measured every `BASE_EVERY` keeps.
    kept_base: usize,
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
    /// The Rapier world that `physics` effects build (see src/physics).
    pub physics: Physics,
    /// Physics snapshots that go with the kept states, for time travel.
    physics_history: physics::History,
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
    /// init's `game` effects (hosted games, src/host.rs), for the engine to
    /// carry out before the next update.
    pub init_games: Vec<Value>,
    /// init's `volume` and `content-scale` effects, put before the first
    /// update's effects.
    init_volume: Vec<Value>,
    /// init's `update-again` and `wake-in` effects, for the window to
    /// schedule the first update of a turn-based game by (#477, #492).
    pub init_wake: Vec<Value>,
    /// How many times init has run: a restart stops the game's sound voices.
    pub starts: u64,
    /// The language a `locale` effect chose (`set-locale`), ahead of the
    /// player's system languages; it outlasts a hot reload and a restart,
    /// like the volume.
    locale_choice: Option<String>,
    /// engine-lang was set since the prelude last loaded.
    lang_set: bool,
    /// The folder `fs` effects work in (see src/files.rs). Read-only until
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
    /// An answered `fs` request changed a file under assets/ (the editor
    /// sliced a sheet, a game wrote a mesh): the renderer should reload
    /// these (`assets/...` paths).
    pub assets_written: Vec<String>,
    /// The game's `http` requests (src/http.rs): sent only when `http.live`
    /// (an interactive run), answered in a later input as input.http.
    pub http: crate::http::Http,
    /// The game's `source` effects (src/plugin_sources.rs, #490): called
    /// only when `sources.mode` is live (an interactive run), answered in a
    /// later input as input.sources.
    pub sources: crate::plugin_sources::Sources,
    /// The game's `notify` effects (src/notify/): system notifications,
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
    /// {"main" ..}` for a gay-server app's folder), passed to init as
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

impl Game {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(dir: &Path, seed: u64, saves: Saves) -> Result<Game> {
        Game::open_net(dir, seed, saves, Value::Null)
    }

    /// Open a game for online play: init sees `net` as env.net.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_net(dir: &Path, seed: u64, saves: Saves, net: Value) -> Result<Game> {
        Game::open_with(dir, seed, saves, net, Value::Null)
    }

    /// Open a game whose init sees `overrides` (`{"scenes": {...},
    /// "prefabs": {...}}`) in place of the files of the same names: a game
    /// hosted by an editor, started from its unsaved scene (src/host.rs).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_with(dir: &Path, seed: u64, saves: Saves, net: Value, overrides: Value) -> Result<Game> {
        Game::open_on(Box::new(crate::platform::Native), dir, seed, saves, net, overrides)
    }

    /// `open_with` on another platform than the desktop's (the browser's).
    pub fn open_on(platform: Box<dyn Platform>, dir: &Path, seed: u64, saves: Saves, net: Value, overrides: Value) -> Result<Game> {
        let mut game = Game::new(platform, dir, seed, saves, net)?;
        game.scene_overrides = overrides;
        game.load_source().context("loading game")?;
        if game.error.is_none() {
            game.start();
        }
        Ok(game)
    }

    /// [`Game::read_config`], with config() as it returned it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_raw_config(dir: &Path) -> Result<(Config, Value)> {
        let mut game = Game::new(Box::new(crate::platform::Native), dir, 0, Saves::default(), Value::Null)?;
        game.load_source().context("loading game")?;
        match game.error {
            Some(e) => Err(anyhow::anyhow!("{e}")),
            None => Ok((game.config, game.raw_config)),
        }
    }

    /// The config of the game in `dir`, read by loading its code without
    /// starting it (no init, no plugin programs): `gay bundle` names a
    /// macOS app after it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_config(dir: &Path) -> Result<Config> {
        Game::read_raw_config(dir).map(|(config, _)| config)
    }

    /// Open the editor game in `dir` for `gay edit <root>`: its `fs`
    /// effects work in `root` (writable), and init sees env.edit.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_edit(dir: &Path, root: &Path, seed: u64, saves: Saves) -> Result<Game> {
        let mut game = Game::new(Box::new(crate::platform::Native), dir, seed, saves, Value::Null)?;
        // The editor game has no player folder of its own: user:// paths fail.
        game.files = crate::files::Files::new(root, crate::files::Access::Write);
        game.files.editing = true;
        game.edit = json!({ "dir": root.to_string_lossy() });
        // A gay-server app: the editor shows its program, not a game.
        if let Some(app) = crate::files::server_app(root) {
            game.edit["server-app"] = json!({ "main": app.main });
        }
        game.load_source().context("loading the editor")?;
        if game.error.is_none() {
            game.start();
        }
        Ok(game)
    }

    fn new(platform: Box<dyn Platform>, dir: &Path, seed: u64, saves: Saves, net: Value) -> Result<Game> {
        let ys = Ys::open()?;
        let mut http = crate::http::Http::default();
        http.transport = platform.http_transport();
        let game = Game {
            ys,
            platform,
            ysc_keys: YscKeyCache::default(),
            dir: dir.to_path_buf(),
            plugins: Vec::new(),
            packages: Vec::new(),
            pack_overrides: Default::default(),
            stamp: Vec::new(),
            good_stamp: Vec::new(),
            config: Config::from_json(&Value::Null),
            raw_config: json!({}),
            first_config: None,
            config_warned: Default::default(),
            scene_overrides: Value::Null,
            time_limit: None,
            state_cache: None,
            has_state: false,
            history: 0,
            history_bytes: 0,
            mem: Default::default(),
            kept: VecDeque::new(),
            kept_growth: VecDeque::new(),
            kept_base: 0,
            measure_every: 1,
            measure_skipped: 0,
            last_growth: 0,
            hist_time: Duration::ZERO,
            hist_total: Duration::ZERO,
            next_keep: 0,
            last_kept: None,
            view: View::default(),
            shaders: Value::Null,
            particles: json!({}),
            particles_from: Value::Null,
            particle_edits: json!({}),
            error: None,
            source_map: SourceMap(Vec::new()),
            file_defs: HashMap::new(),
            init_shape: None,
            profiling: false,
            profile_kept: None,
            profile_tick: 0,
            tick: 0,
            seed,
            saves,
            data: Map::new(),
            scenes: Scenes::default(),
            scenes_stamp: Vec::new(),
            scene_error: false,
            scene_edit: None,
            ys_time: Duration::ZERO,
            net,
            catching_up: false,
            lobby: Value::Null,
            physics: Physics::default(),
            physics_history: physics::History::default(),
            frames: HashMap::new(),
            picks: Vec::new(),
            rate_override: None,
            config_rate: 60,
            init_games: Vec::new(),
            init_volume: Vec::new(),
            init_wake: Vec::new(),
            starts: 0,
            locale_choice: None,
            lang_set: false,
            files: crate::files::Files::new(dir, crate::files::Access::Read).with_user(dir.join("user")),
            fs_requests: Vec::new(),
            load_requests: Vec::new(),
            http,
            sources: crate::plugin_sources::Sources::new(if mode() == "shot" { crate::plugin_sources::Mode::Off } else { crate::plugin_sources::Mode::Quiet }),
            notify: crate::notify::Notify::new(if mode() == "shot" { crate::notify::Mode::Off } else { crate::notify::Mode::Quiet }),
            fs_events: Map::new(),
            assets_written: Vec::new(),
            dialogs: Default::default(),
            recorded: false,
            secrets_in_memory: false,
            init_secrets: Vec::new(),
            edit: Value::Null,
        };
        Ok(game)
    }

    /// (Re)compile the game's sources (`src/*.ys`, then main.ys) into the
    /// persistent YS runtime.
    fn load_source(&mut self) -> Result<()> {
        self.stamp = stamp(&*self.platform, &watched(&*self.platform, &self.dir));
        let (texts, packages) = game_texts(&*self.platform, &self.dir)?;
        crate::packs::set_wanted(&self.dir, (wanted_plugins(&*self.platform, &self.dir).0, packages.clone()));
        // A plugin folder nothing requires doesn't load: say so once a game.
        for name in unused_plugins(&*self.platform, &self.dir) {
            let w = format!("plugins/{name}/ doesn't load: add {name} to config's requires: to turn it on");
            if self.config_warned.insert(w.clone()) {
                eprintln!("warning: {w}");
            }
        }
        self.packages = packages;
        if let Some(e) = plugin_problem(&*self.platform, &self.dir) {
            self.error = Some(e);
            return Ok(());
        }
        // Data files are read with the source, so editing one and then
        // restarting (or hot reloading before init) picks up the change.
        match save::read_data(&*self.platform, &self.dir) {
            Ok(d) => self.data = d,
            Err(e) => {
                self.error = Some(format!("{e:#}"));
                return Ok(());
            }
        }
        if !self.refresh_scenes() {
            return Ok(());
        }
        // The prelude loads first, as its own program under its own name, so
        // an error inside a prelude function names the prelude's line. Then
        // the plugins line, the game's files and the driver; errors report
        // each file's own line numbers.
        self.lang_set = false;
        if let Err(e) = self.ys.eval_named("prelude", &format!("!ys-0\n{PRELUDE}=>: nil\n")) {
            self.error = Some(format!("prelude: {e}"));
            return Ok(());
        }
        let plugins = match plugin_setup(&*self.platform, &self.dir, texts.iter().map(|(n, _)| n.as_str()), &self.packages) {
            Ok(p) => p,
            Err(e) => {
                self.error = Some(e);
                return Ok(());
            }
        };
        for w in &plugins.warnings {
            eprintln!("warning: {w}");
        }
        // The game's own files naming a package's internal files.
        for w in self.export_warnings(&texts) {
            if self.config_warned.insert(w.clone()) {
                eprintln!("warning: {w}");
            }
        }
        self.plugins = plugins.names;
        if let Err(e) = self.load_wasm_plugins() {
            self.error = Some(e);
            return Ok(());
        }
        let pre = plugins.line;
        let (body, map) = join_sources(1 + pre.lines().count() as i64, &texts);
        let src = format!("!ys-0\n{pre}{body}{DRIVER}\n=>: nil\n");
        match self.ys.eval(&src) {
            Ok(_) => {
                self.error = None;
                self.good_stamp = self.stamp.clone();
                self.source_map = map;
                // The debugger's breakpoints follow the files to their new lines.
                if self.debug_state()["on"] == true {
                    self.debug(&json!({}));
                }
                {
                    let mut defs = HashMap::new();
                    let mut init_shape = None;
                    for (name, text) in &texts {
                        if let Ok(info) = gay_ys_host::inspect_defs(text) {
                            if info.init_shape.is_some() {
                                init_shape = info.init_shape.clone();
                            }
                            defs.insert(name.clone(), info);
                        }
                    }
                    let has_plugins = defs.keys().any(|f| f.starts_with("plugins/"));
                    let (warnings, clash) = if has_plugins { plugin_clashes(prelude_defs(), &defs) } else { (vec![], None) };
                    for w in warnings {
                        if self.config_warned.insert(w.clone()) {
                            eprintln!("warning: {w}");
                        }
                    }
                    if let Some(e) = clash {
                        self.error = Some(e);
                    }
                    self.file_defs = defs;
                    self.init_shape = init_shape;
                }
                self.refresh_config_and_shaders();
            }
            Err(e) => self.error = Some(self.place_error(&e.0, &map, &texts)),
        }
        Ok(())
    }

    /// Load the modules of the game's `kind: wasm` plugins (#489) into its
    /// runtime, before its code: a hot reload loads each one again in its
    /// old place, and drops the ones the game no longer has.
    fn load_wasm_plugins(&mut self) -> std::result::Result<(), String> {
        let manifests = package_manifests(&*self.platform, &self.dir, &self.packages)?;
        let wasm = crate::plugin_manifest::wasm_plugins(&manifests);
        let ysc = self.ys.ysc();
        for (name, spec) in &wasm {
            let path = self.dir.join("plugins").join(name).join(&spec.module);
            let bytes = self.platform.read(&path).map_err(|e| format!("plugins/{name}/{}: {e}", spec.module))?;
            ysc.load_wasm(name, &bytes, &wasm_functions(spec)).map_err(|e| {
                let e = e.strip_prefix(&format!("{name}.wasm: ")).unwrap_or(&e);
                format!("plugins/{name}/{}: {e}", spec.module)
            })?;
        }
        ysc.keep_wasm(&wasm.into_iter().map(|(n, _)| n).collect::<Vec<_>>());
        Ok(())
    }

    fn refresh_config_and_shaders(&mut self) {
        let cfg = self.ys.eval("!ys-0\n=>: (if (resolve (quote config)) (config) {})\n");
        match cfg {
            Ok(mut v) => {
                // A sandboxed game's config is the one it started with
                // (src/sandbox.rs).
                #[cfg(not(target_arch = "wasm32"))]
                if crate::sandbox::current().is_some_and(|a| !a.all)
                    && let Some(first) = &self.first_config
                {
                    v = first.clone();
                }
                let mut warn = crate::config_keys::check(&v);
                match &self.first_config {
                    Some(first) => warn.extend(crate::config_keys::keep_start_only(first, &mut v)),
                    None if v.is_object() => self.first_config = Some(v.clone()),
                    None => {}
                }
                self.config = Config::read(&v, &mut warn);
                // Sandboxed: http only to the hosts the launcher allowed too.
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(a) = crate::sandbox::current() {
                    self.config.http = a.http_hosts(&self.config.http);
                }
                apply_memory_limit(&v, &mut warn);
                self.config_rate = self.config.tick_rate;
                if let Some(r) = self.rate_override {
                    self.config.tick_rate = r;
                }
                match crate::version::check_engine(v.get("engine")) {
                    Ok(None) => {}
                    Ok(Some(warning)) => eprintln!("warning: {warning}"),
                    Err(e) => self.error = Some(format!("config(): {e}")),
                }
                for w in crate::plugin_manifest::config_warnings(&v, &self.plugins) {
                    eprintln!("warning: {w}");
                }
                let packs: Vec<String> = crate::packs::all(&*self.platform, &self.dir).into_iter().map(|(n, _)| n).collect();
                let (o, w) = crate::pack_override::Overrides::read(&v, &packs);
                warn.extend(w);
                // Files the packages moved (renamed: in their plugin.yaml).
                let manifests = package_manifests(&*self.platform, &self.dir, &self.packages).unwrap_or_default();
                let o = o.with_renames(&crate::plugin_manifest::renames(&manifests));
                crate::packs::set_overrides(&self.dir, o.clone());
                self.pack_overrides = o;
                // A game's own plugins/<name>/ stands in for the built-in
                // package of that name, so requires: may name it too.
                if self.error.is_none()
                    && let Err(e) = crate::capabilities::check_requires(
                        v.get("requires"),
                        &self.plugins,
                        &builtin_names(),
                        &gay_ys_host::plugins::names(),
                    )
                {
                    self.error = Some(format!("config(): {e}"));
                }
                // And what the plugins it loads require.
                let needs = crate::plugin_manifest::capabilities_of(&manifests, &self.plugins, crate::capabilities::ALL);
                if self.error.is_none()
                    && let Err(e) = crate::capabilities::check_plugin_needs(&needs)
                {
                    self.error = Some(format!("config(): {e}"));
                }
                // Each warning once a game, not on every hot reload.
                for w in warn {
                    if self.config_warned.insert(w.clone()) {
                        eprintln!("warning: config: {w}");
                    }
                }
                self.sources.allowed = crate::plugin_sources::required(&v);
                // The game's own plugins/<name>/ of kind: source run as
                // programs (src/process_source.rs), before a compiled-in
                // plugin of the same name.
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let procs = crate::process_source::specs(&self.dir, &self.plugins, &manifests);
                    // The folder a compiled-in source may work in: the
                    // game's, or in the editor the folder being edited.
                    let root = self.files.root.clone();
                    self.sources.backends = Box::new(move |name| match procs.get(name) {
                        Some(spec) => Some(Box::new(crate::process_source::ProcessSource::new(spec.clone())) as Box<dyn gay_ys_host::plugins::source::SourceBackend>),
                        None => gay_ys_host::plugins::source_backend_in(name, &root),
                    });
                    // Sources reach the system: none for a sandboxed game.
                    if crate::sandbox::current().is_some_and(|a| !a.all) {
                        self.sources.backends = Box::new(|_| None);
                        self.sources.off = Some("a sandboxed game runs no sources (they reach the system)".into());
                    }
                }
                self.raw_config = if v.is_object() { v } else { json!({}) };
            }
            Err(e) => self.error = Some(format!("config(): {e}")),
        }
        match self.ys.eval("!ys-0\n=>: deref(engine-shaders)\n") {
            Ok(v) => self.shaders = v,
            Err(e) => self.error = Some(format!("defshader: {e}")),
        }
        self.load_font_metrics();
        self.apply_lang();
        self.refresh_particles();
    }

    /// Hand particles/ (with the editor's overrides and live edits, and the
    /// frame clips in animations/ its sprites play) to the prelude's
    /// `particle-registry`, for the renderer, and print the warnings in
    /// particles/ and vfx/ (unknown keys, which they ignore). Only when they
    /// changed, and never for a game without particle or effect files.
    pub fn refresh_particles(&mut self) {
        let mut from = json!({"particles": self.env_scenes("particles"), "animations": self.env_scenes("animations"), "vfx": self.env_scenes("vfx")});
        for kind in PARTICLE_KINDS {
            if let (Some(edits), Some(files)) = (self.particle_edits.get(kind).and_then(Value::as_object), from[kind].as_object_mut()) {
                for (name, v) in edits {
                    if v.is_null() {
                        files.remove(name);
                    } else {
                        files.insert(name.clone(), v.clone());
                    }
                }
            }
        }
        if from == self.particles_from {
            return;
        }
        let empty = |k: &str| from[k].as_object().is_none_or(|m| m.is_empty());
        self.particles = if empty("particles") && empty("vfx") {
            json!({})
        } else {
            match self.ys.eval(&format!("!ys-0
engine-particles-in =:: {from}
=>: engine-particle-files(engine-particles-in)
")) {
                Ok(mut v) => {
                    print_vfx_warnings(&v["vfx-warnings"]);
                    let mut systems = v["systems"].take();
                    print_particle_warnings(&mut systems);
                    if systems.is_object() { systems } else { json!({}) }
                }
                Err(e) => {
                    // Every system draws as this error.
                    let why = json!({"error": format!("particle-registry: {}", e.0)});
                    let names = from["particles"].as_object().map(|m| m.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
                    Value::Object(names.into_iter().map(|k| (k, why.clone())).collect())
                }
            }
        };
        self.particles_from = from;
    }

    /// Note particles/, animations/ and vfx/ files that an input.scene-edit
    /// changes, so the renderer draws the edited systems and new warnings print.
    fn note_particle_edit(&mut self, input: &Value) {
        let Some(edit) = input.get("scene-edit") else { return };
        let mut changed = false;
        for kind in PARTICLE_KINDS {
            if let Some(m) = edit.get(kind).and_then(Value::as_object).filter(|m| !m.is_empty()) {
                if !self.particle_edits[kind].is_object() {
                    self.particle_edits[kind] = json!({});
                }
                for (k, v) in m {
                    self.particle_edits[kind][k] = v.clone();
                }
                changed = true;
            }
        }
        if changed {
            self.refresh_particles();
        }
    }

    /// Hand lang/*.yaml, the wanted languages and config's default-locale
    /// to the prelude as engine-lang (76-lang.ys `lang-impl-load`), which
    /// picks the language `tr` uses. Runs after each load, when a file in
    /// lang/ changes and on a `locale` effect.
    fn apply_lang(&mut self) {
        let arg = self.lang_arg();
        if arg["files"].as_object().is_some_and(|m| m.is_empty()) && !self.lang_set {
            // The prelude's own engine-lang is already the empty one.
            return;
        }
        self.lang_set = true;
        if let Err(e) = self.ys.eval(&format!("!ys-0
engine-lang-in =:: {arg}
engine-lang =: lang-impl-load(engine-lang-in)
=>: nil
")) {
            self.error = Some(format!("lang: {e}"));
        }
    }

    /// What `lang-impl-load` gets: `{"files": {locale: table}, "want":
    /// [code ..], "fallback": default-locale}` (also `dump`'s "lang").
    pub fn lang_arg(&self) -> Value {
        let want: Vec<String> = self.locale_choice.iter().cloned().chain(player_locales()).collect();
        let fallback = self.raw_config.get("default-locale").cloned().unwrap_or(Value::Null);
        json!({"files": self.scenes.lang(), "want": want, "fallback": fallback})
    }

    /// Take `locale` effects out of fx (`set-locale`): the last one wins,
    /// and null goes back to the system languages.
    fn apply_locale(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (mine, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(is_locale_effect);
        if let Some(last) = mine.last() {
            let choice = last["locale"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
            if choice != self.locale_choice {
                self.locale_choice = choice;
                self.apply_lang();
            }
        }
        rest
    }

    /// Name the file a load error is in. Most errors carry a line number in
    /// the joined source; some (an unclosed paren) don't. Then each file
    /// changed since the last good load is compiled alone, in load order,
    /// and the first that fails is the one. (A file that compiles is
    /// evaluated by that, which a successful reload would do anyway.)
    fn place_error(&self, msg: &str, map: &SourceMap, texts: &[(String, String)]) -> String {
        let fixed = map.fix(msg);
        if texts.len() < 2 || map.has_position(msg) {
            return fixed;
        }
        let changed = |name: &str| {
            let path = self.dir.join(name);
            let now = self.stamp.iter().find(|(p, _)| *p == path);
            let then = self.good_stamp.iter().find(|(p, _)| *p == path);
            now.is_none() || now != then
        };
        for (name, text) in texts.iter().filter(|(n, _)| changed(n)) {
            let (body, one) = join_sources(1, std::slice::from_ref(&(name.clone(), text.clone())));
            if let Err(e) = self.ys.eval(&format!("!ys-0\n{body}=>: nil\n")) {
                let normalized = e.0.replace("ys-eval:", "ys:");
                let f = one.fix(&normalized);
                return if f.starts_with(&format!("{name}:")) {
                    f
                } else {
                    f.replacen("main.ys: ", &format!("{name}: "), 1)
                };
            }
        }
        fixed
    }

    /// Hand the metrics of the fonts in `assets/` to the prelude, for
    /// `text-width` and friends (`engine-fonts` in 75-text.ys).
    fn load_font_metrics(&mut self) {
        let fonts = game_fonts(&*self.platform, &self.dir);
        let (mut metrics, problems) = crate::fonts::metrics_of(fonts, |p| self.platform.read(p));
        for p in problems {
            eprintln!("{p}");
        }
        // Each font's fallback fonts (config `fonts`), for text-width; a
        // problem is said once a game, not on every reload.
        for p in crate::fonts::add_fallbacks(&mut metrics, &self.config.font_fallbacks) {
            if self.config_warned.insert(p.clone()) {
                eprintln!("warning: config: {p}");
            }
        }
        if metrics.as_object().is_some_and(|m| !m.is_empty())
            && let Err(e) = self.ys.eval(&format!("!ys-0\nengine-fonts =:: {metrics}\nreset!: rich-impl-cache {{}}\n=>: nil\n")) {
            self.error = Some(format!("font metrics: {e}"));
        }
    }

    /// Game time in seconds for shaders. It comes from the tick count, not the
    /// clock, so headless shots and replays render the same pixels.
    pub fn time(&self) -> f32 {
        match self.config.tick_rate {
            0 => 0.0,
            r => (self.tick as f64 / r as f64) as f32,
        }
    }

    /// The env init gets (`gay dump` prints it).
    pub fn env(&self) -> Value {
        let mut env = json!({
            "seed": self.seed % 2147483648,
            "engine": crate::version::VERSION,
            // "desktop" for every run of this binary: run, shot, test, replay, dump.
            // The browser page says "web" (web/engine.js initEnv).
            "platform": "desktop",
            // run, replay, shot or test (#490): what kind of run this is.
            "mode": mode(),
            "width": self.config.width,
            "height": self.config.height,
            "saves": self.saves.slots,
            "data": self.data,
            "scenes": self.env_scenes("scenes"),
            "prefabs": self.env_scenes("prefabs"),
            "animations": self.env_scenes("animations"),
            "tilesets": self.env_scenes("tilesets"),
            "particles": self.env_scenes("particles"),
            "vfx": self.env_scenes("vfx"),
            "input": self.env_input(),
        });
        // config servers with --server overrides in place; left out when the
        // game lists none, so older games' env is as it was.
        if !self.config.servers.is_empty() {
            env["servers"] = Value::Object(self.config.servers.clone());
        }
        // dialogue/*.yarn as text, for the yarn package (docs/plugins/yarn.md);
        // left out when there is none, so older games' env is as it was.
        let dialogue = self.scenes.get(scenes::DIALOGUE);
        if !dialogue.is_empty() {
            env["dialogue"] = Value::Object(dialogue.clone());
        }
        // story/*.ir.json as text, for the avg package (docs/plugins/avg.md).
        let story = self.scenes.get(scenes::STORY);
        if !story.is_empty() {
            env["story"] = Value::Object(story.clone());
        }
        if !self.net.is_null() {
            env["net"] = self.net.clone();
        }
        if !self.lobby.is_null() {
            env["lobby"] = self.lobby.clone();
        }
        if !self.edit.is_null() {
            env["edit"] = self.edit.clone();
        } else if let Some(e @ Value::Object(_)) = self.scene_overrides.get("edit") {
            // A hosted game under the scene editor: the scene file it has open.
            env["edit"] = e.clone();
        }
        env
    }

    /// Call init(env) with a fresh state.
    pub fn start(&mut self) {
        self.tick = 0;
        self.starts += 1;
        self.drop_all_frames();
        // init sees the files as they are now, so there is nothing to tell it.
        self.scene_edit = None;
        self.particle_edits = json!({});
        self.refresh_particles();
        self.physics.reset();
        self.picks.clear();
        if self.rate_override.take().is_some() {
            self.config.tick_rate = self.config_rate;
        }
        self.fs_requests.clear();
        self.load_requests.clear();
        self.fs_events.clear();
        self.files.clear_watches();
        self.http.reset();
        self.sources.reset();
        self.notify.reset();
        let started = self.platform.now();
        let r = self.ys.call("engine-start-env", &[self.env()]);
        self.ys_time = self.platform.now().saturating_sub(started);
        self.finish_start(r);
    }

    /// init's answer: keep the effects it may have.
    fn finish_start(&mut self, r: Result<Value, YsError>) {
        match self.take_step(r, "init") {
            // Only save, physics, fs, pick, game, locale, volume, content-scale,
            // font-fallback, mesh, sound-make, update-again and wake-in effects are honoured from init (the web build applies all of
            // them; saves and physics must match so both keep the same slots
            // and the same world). fs requests are answered in the first
            // update's input, and volume, content-scale, font-fallback, mesh and sound-make effects come
            // out with the first update's effects (a game sets the player's
            // saved levels and zoom, and makes its meshes and sounds, in init).
            // Picks wait for the first update's input, as update's wait for
            // the next one.
            Ok(fx) => {
                let (picks, fx): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::draw::is_pick);
                self.picks = picks;
                let fx = self.take_fs(fx);
                let fx = self.take_load(fx);
                let fx = self.take_http(fx, true);
                let fx = self.take_sources(fx);
                let fx = self.take_notify(fx);
                let fx = self.take_secrets(fx);
                let fx = self.apply_saves(fx);
                let fx = self.apply_locale(fx);
                self.apply_physics(&fx);
                self.init_volume = fx.iter().filter(|e| crate::audio::is_volume_effect(e) || crate::audio::is_listener_effect(e) || e.get("content-scale").is_some() || e.get("font-fallback").is_some() || e.get("mesh-make").is_some() || e.get("mesh-free").is_some() || e.get("sound-make").is_some()).cloned().collect();
                self.init_wake = fx.iter().filter(|e| e.get("update-again").is_some() || e.get("wake-in").is_some()).cloned().collect();
                self.init_games = fx.into_iter().filter(|e| e.get("game").is_some()).collect();
            }
            Err(e) => self.error = Some(e.0),
        }
    }

    /// Take init's `mesh-make` and `mesh-free` effects out of the ones waiting for the first
    /// update: a window applies them as soon as it has a renderer, so the first frame has the meshes.
    pub fn take_init_meshes(&mut self) -> Vec<Value> {
        let (meshes, rest) =
            std::mem::take(&mut self.init_volume).into_iter().partition(|e| e.get("mesh-make").is_some() || e.get("mesh-free").is_some());
        self.init_volume = rest;
        meshes
    }

    /// Take `tick-rate` effects out of fx and change the rate (0 is
    /// turn-based). The next update's dt follows it; recordings keep working
    /// because each input carries its dt.
    fn apply_tick_rate(&mut self, fx: Vec<Value>) -> Vec<Value> {
        fx.into_iter()
            .filter(|e| match tick_rate_effect(e) {
                None => true,
                Some(Some(r)) => {
                    self.rate_override = Some(r);
                    self.config.tick_rate = r;
                    false
                }
                Some(None) => {
                    eprintln!("tick-rate wants a whole number from 0 to 1000: {e}");
                    false
                }
            })
            .collect()
    }

    /// Warnings for the game's own code (`texts`, its source files) and data
    /// files naming a package's internal file (src/pack_exports.rs).
    fn export_warnings(&self, texts: &[(String, String)]) -> Vec<String> {
        let manifests = package_manifests(&*self.platform, &self.dir, &self.packages).unwrap_or_default();
        let exports = package_exports(&manifests);
        if exports.is_empty() {
            return vec![];
        }
        let mut files: Vec<(String, String)> =
            texts.iter().filter(|(n, _)| !n.starts_with("plugins/")).cloned().collect();
        for kind in scenes::KINDS {
            for (name, v) in self.scenes.get(kind) {
                if !name.starts_with(crate::packs::SCHEME) {
                    files.push((format!("{kind}/{name}.yaml"), v.to_string()));
                }
            }
        }
        crate::pack_exports::warnings(&files, &exports)
    }

    /// env.scenes, env.prefabs, env.animations, env.tilesets or env.particles: the files, with `scene_overrides` in place
    /// of the ones of the same names.
    fn env_scenes(&self, kind: &str) -> Value {
        let mut m = self.scenes.get(kind).clone();
        if let Some(o) = self.scene_overrides.get(kind).and_then(Value::as_object) {
            m.extend(o.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        // Package files the game's config replaces with its own.
        self.pack_overrides.data(&mut m);
        Value::Object(m)
    }

    /// env.input: input.yaml, or the `input` override an editor gave.
    fn env_input(&self) -> Value {
        match self.scene_overrides.get(scenes::INPUT) {
            Some(v @ Value::Object(_)) => v.clone(),
            _ => self.scenes.input(),
        }
    }

    /// Run one update from a live [`Input`] without constructing `serde_json::Value`.
    pub fn update_input(&mut self, input: &Input, dt: f64) -> Vec<Value> {
        if self.error.is_some() || self.debug_paused() {
            return Vec::new();
        }
        let map = input.to_ysc(dt, self.tick, &mut self.ysc_keys);
        self.update_ysc(YscValue::map(map), dt)
    }

    /// Run one update. Returns the effects the game asked for.
    pub fn update(&mut self, input: &Value) -> Vec<Value> {
        if self.error.is_some() || self.debug_paused() {
            return Vec::new();
        }
        let dt = input.get("dt").and_then(Value::as_f64).unwrap_or(0.0);
        self.note_particle_edit(input);
        let ysc_input = match input {
            Value::Object(o) => YscValue::map(from_json_object_interned(o, &mut self.ysc_keys)),
            other => from_json_interned(other, &mut self.ysc_keys),
        };
        self.update_ysc(ysc_input, dt)
    }

    /// Make a step's call on this game's runtime.
    pub fn run(&self, call: &Call) -> Result<Value, YsError> {
        match call {
            Call::Eval(src) => self.ys.eval_step(src),
            Call::Fn(name, args) => self.ys.call(name, args),
        }
    }

    fn update_ysc(&mut self, mut input: YscValue, dt: f64) -> Vec<Value> {
        let keep = (self.history > 0).then_some(self.next_keep);
        if let Some(report) = self.physics.tick(dt)
            && let YscValue::Map(m) = &mut input
        {
            let phys_val = crate::load::trusted_json(&report)
                .map(|v| from_json_interned(&v, &mut self.ysc_keys))
                .unwrap_or(YscValue::Nil);
            std::rc::Rc::make_mut(m).insert(self.ysc_keys.physics.clone(), phys_val);
        }
        let forget = self.forget_id().map_or(YscValue::Nil, |k| {
            i64::try_from(k).map(YscValue::Int).unwrap_or(YscValue::Float(k as f64))
        });
        let (name, args) = match keep {
            Some(id) => (
                "engine-tick-keep",
                vec![
                    input,
                    i64::try_from(id).map(YscValue::Int).unwrap_or(YscValue::Float(id as f64)),
                    forget,
                ],
            ),
            None => ("engine-tick", vec![input]),
        };
        self.picks.clear();
        self.fs_requests.clear();
        self.http.settle();
        self.sources.settle();
        self.notify.settle();
        let started = self.platform.now();
        let traced = self.trace_start();
        let r = self.ys.ysc().call_values(name, &args);
        self.ys_time = self.platform.now().saturating_sub(started);
        self.trace_tick(traced, "tick");
        let res = self.take_step_ysc(r, "update");
        self.finish_update(res, keep, dt)
    }

    fn finish_update(&mut self, res: Result<Vec<Value>, YsError>, keep: Option<u64>, dt: f64) -> Vec<Value> {
        match res {
            Ok(fx) => {
                self.tick += 1;
                crate::memprof::sample(self, false);
                let (picks, fx): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::draw::is_pick);
                self.picks = picks;
                let fx = self.take_fs(fx);
                let fx = self.take_load(fx);
                let fx = self.take_http(fx, true);
                let fx = self.take_sources(fx);
                let fx = self.take_notify(fx);
                let fx = self.take_secrets(fx);
                let fx = self.apply_saves(fx);
                let fx = self.apply_tick_rate(fx);
                let fx = self.apply_locale(fx);
                let pfx = self.apply_physics(&fx);
                let fx = if self.init_volume.is_empty() {
                    fx
                } else {
                    std::mem::take(&mut self.init_volume).into_iter().chain(fx).collect()
                };
                if let Some(id) = keep {
                    let t0 = self.platform.now();
                    self.kept_now(id);
                    self.physics_history.keep(id, &self.physics, Some((dt, pfx)));
                    self.trim_history_to_bytes();
                    self.hist_time = self.platform.now().saturating_sub(t0);
                    self.hist_total += self.hist_time;
                    if let Some(&oldest) = self.kept.front() {
                        self.physics_history.trim(oldest);
                    }
                }
                fx.into_iter().filter(|e| !Physics::is_effect(e)).collect()
            }
            Err(e) => {
                self.error = Some(e.0);
                Vec::new()
            }
        }
    }

    /// Keep the `fs` effects among fx for the next input; returns the rest.
    fn take_fs(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (reqs, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::files::is_effect);
        if !reqs.is_empty() && !self.net.is_null() {
            eprintln!("[fs] files are off in online games: {} request(s) dropped", reqs.len());
            return rest;
        }
        self.fs_requests = reqs;
        rest
    }

    /// Keep the `load` effects among fx (`{"load": "slot"}`) for the next
    /// input; returns the rest. Online they are dropped: every machine
    /// would have to hold the same slots, and rolled-back ticks must not
    /// read them.
    fn take_load(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (reqs, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(|e| e.get("load").is_some());
        if reqs.is_empty() {
            return rest;
        }
        if !self.net.is_null() {
            eprintln!("[load] saves are off in online games: {} request(s) dropped", reqs.len());
            return rest;
        }
        for r in &reqs {
            match r.get("load").and_then(Value::as_str).filter(|s| crate::save_slot::valid_slot(s)) {
                // Once per slot: a hosted game's requests are never answered.
                Some(slot) => if !self.load_requests.iter().any(|s| s == slot) { self.load_requests.push(slot.to_string()) },
                None => eprintln!("load: wants a slot name (letters, digits, - and _), got {}", r["load"]),
            }
        }
        rest
    }

    /// Are `load` requests waiting for the next input?
    pub fn has_load_requests(&self) -> bool {
        !self.load_requests.is_empty()
    }

    /// Answer the waiting `load` requests as input.load, `{slot: data}`
    /// (nil for an empty slot). It reads the slots in memory, which every
    /// `save` has already changed, so a replay (which starts from the
    /// recording's slots and applies its saves in memory) gets the same
    /// answers; an input that already has load keeps it.
    pub fn answer_load(&mut self, input: &mut Value) {
        if self.load_requests.is_empty() || !input.is_object() {
            return;
        }
        let slots = std::mem::take(&mut self.load_requests);
        if input.get("load").is_none() {
            let m: Map<String, Value> = slots.into_iter().map(|s| (s.clone(), self.saves.slots.get(&s).cloned().unwrap_or(Value::Null))).collect();
            input["load"] = Value::Object(m);
        }
    }

    /// Take the `http` effects among fx (src/http.rs); returns the rest.
    /// Online, `settled` says the tick can't run again (init, a lockstep
    /// update): its requests go out now. A rollback tick (`advance`) keeps
    /// them in the list, for `commit_saves` once the tick is confirmed.
    fn take_http(&mut self, fx: Vec<Value>, settled: bool) -> Vec<Value> {
        if self.net.is_null() {
            return self.http.take(fx, &self.config.http);
        }
        if settled { self.send_online_http(fx) } else { fx }
    }

    /// Take the `source` effects among fx (src/plugin_sources.rs); returns
    /// the rest. Online games don't call sources (each machine would get its
    /// own answer at its own tick): they are dropped.
    fn take_sources(&mut self, fx: Vec<Value>) -> Vec<Value> {
        if self.net.is_null() {
            return self.sources.take(fx);
        }
        let (asks, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::plugin_sources::is_effect);
        if !asks.is_empty() {
            eprintln!("[source] sources are off in online games: {} dropped", asks.len());
        }
        rest
    }

    /// Take the `notify` effects among fx (src/notify/); returns the rest.
    /// Online games drop them: every machine runs every player's update.
    fn take_notify(&mut self, fx: Vec<Value>) -> Vec<Value> {
        if self.net.is_null() {
            return self.notify.take(fx, &self.config.title, &self.config.app_id);
        }
        let (asks, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::notify::is_effect);
        if !asks.is_empty() {
            eprintln!("[notify] notifications are off in online games: {} dropped", asks.len());
        }
        rest
    }

    /// Keep the secrets of the `secret` effects among fx (src/http.rs,
    /// src/secrets.rs); returns the rest. Only an interactive run keeps them:
    /// a replay, `shot` or `test` runs the effects without touching the
    /// player's store, and online games have none.
    fn take_secrets(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (sets, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::http::is_secret_effect);
        if sets.is_empty() {
            return rest;
        }
        if !self.net.is_null() {
            eprintln!("[secret] secrets are off in online games: {} dropped", sets.len());
            return rest;
        }
        if !self.http.live {
            // init runs before a run turns live (use_secrets): keep its
            // secrets for then. Other runs never keep any.
            if self.tick == 0 {
                self.init_secrets.extend(sets);
            }
            return rest;
        }
        self.keep_secrets(&sets);
        rest
    }

    /// Keep the secrets of these `secret` effects (the store writes them out).
    fn keep_secrets(&mut self, sets: &[Value]) {
        for e in sets {
            let kept = crate::http::secret_effect(e).and_then(|(name, value)| self.http.secrets.set(name, value));
            if let Err(err) = kept {
                eprintln!("[secret] {err}");
            }
        }
        if std::mem::take(&mut self.secrets_in_memory) {
            eprintln!("[secret] no user data folder: the secrets last until the game closes");
        }
    }

    /// An interactive run: the game's secrets are kept in `store`
    /// (src/secrets.rs; None: in memory, until the game closes).
    pub fn use_secrets(&mut self, store: Option<Box<dyn crate::http::SecretStore>>) {
        match store {
            Some(s) => self.http.secrets = s,
            None => self.secrets_in_memory = true,
        }
        let init = std::mem::take(&mut self.init_secrets);
        if !init.is_empty() {
            self.keep_secrets(&init);
        }
    }

    /// Online: send the `http` effects among fx, those whose `"from"` player
    /// (default 0) is this machine, and drop them on the others. The answer
    /// goes to nobody: it would reach one machine only and desync the game.
    fn send_online_http(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (reqs, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::http::is_effect);
        let me = self.net.get("me").and_then(Value::as_u64);
        for e in &reqs {
            let from = match e.get("from") {
                None | Some(Value::Null) => Some(0),
                Some(f) => f.as_u64().or_else(|| {
                    eprintln!("[http] {}: \"from\" wants a player number (0 is the first), got {f}", crate::http::request_id(e));
                    None
                }),
            };
            if from.is_some() && from == me && !self.catching_up {
                self.http.send_unanswered(e, &self.config.http);
            }
        }
        rest
    }

    /// Is an `http` answer waiting for the next input? (Sends queued
    /// requests first.)
    pub fn http_waiting(&mut self) -> bool {
        self.http.waiting()
    }

    /// Put the `http` answers that came back into input.http (a replayed
    /// input keeps its recorded ones).
    pub fn answer_http(&mut self, input: &mut Value) {
        self.http.answer(input);
    }

    /// Is a `source` answer or stream event waiting for the next input?
    pub fn sources_waiting(&mut self) -> bool {
        self.sources.waiting()
    }

    /// Put the `source` answers and events into input.sources (a replayed
    /// input keeps its recorded ones).
    pub fn answer_sources(&mut self, input: &mut Value) {
        self.sources.answer(input);
    }

    /// Is the `notify` effect's `ask` answer waiting for the next input?
    pub fn notify_waiting(&mut self) -> bool {
        self.notify.waiting()
    }

    /// Put the `notify` answer into input.notify (a replayed input keeps its
    /// recorded one).
    pub fn answer_notify(&mut self, input: &mut Value) {
        self.notify.answer(input);
    }

    /// Are `fs` requests waiting for the next input?
    pub fn has_fs_requests(&self) -> bool {
        !self.fs_requests.is_empty() || !self.fs_events.is_empty()
    }

    /// Did a watched file change (an fs `watch`)? The change waits for the
    /// next input's fs. Returns true when one did.
    pub fn poll_watches(&mut self) -> bool {
        match self.files.poll_watches() {
            Some(events) => {
                self.fs_events.extend(events);
                true
            }
            None => false,
        }
    }

    /// Did the player close a dialog (`fs` save-as, offer, open-file)? Its
    /// answer waits for the next input's fs. Cheap: call it every frame.
    pub fn poll_dialogs(&mut self) -> bool {
        let closed = self.dialogs.poll();
        let any = !closed.is_empty();
        self.fs_events.extend(closed);
        any
    }

    /// Answer the waiting `fs` requests as input.fs. An input that already
    /// has fs (a replay) keeps its recorded answers: replays never touch
    /// the files again.
    pub fn answer_fs(&mut self, input: &mut Value) {
        self.answer_fs_with(input, &mut crate::files::no_canvases)
    }

    /// `answer_fs`, reading canvases back with `canvases` for a `write` or
    /// `save-as` of a canvas (src/gpu.rs `canvas_png`).
    pub fn answer_fs_with(&mut self, input: &mut Value, canvases: &mut crate::files::CanvasPng<'_>) {
        if (self.fs_requests.is_empty() && self.fs_events.is_empty()) || !input.is_object() {
            return;
        }
        let reqs = std::mem::take(&mut self.fs_requests);
        let events = std::mem::take(&mut self.fs_events);
        if input.get("fs").is_none() {
            // Dialogs answer in a later input, once the player chose (a bad
            // request at once, with the error). Outside a live run nothing
            // answers them: a replay's recording brings the player's answer.
            let (dialogs, reqs): (Vec<Value>, Vec<Value>) = reqs.into_iter().partition(crate::fs_check::is_dialog);
            let mut failed = Map::new();
            for r in dialogs {
                let id = crate::files::request_id(&r);
                if self.files.access == crate::files::Access::Read {
                    if mode() != "replay" && !self.recorded {
                        eprintln!("[fs] {}: only a live run asks the player; the request waits unanswered", r["fs"].as_str().unwrap_or("fs"));
                    }
                    continue;
                }
                match self.files.dialog_job(&r, canvases) {
                    Ok(job) => self.dialogs.start(id, job),
                    Err(e) => {
                        failed.insert(id, json!({ "error": e }));
                    }
                }
            }
            let mut fs = match self.files.answer_with(&reqs, canvases) {
                Value::Object(m) => m,
                _ => Map::new(),
            };
            for r in &reqs {
                if fs.get(&crate::files::request_id(r)).is_some_and(|a| a.get("error").is_none()) {
                    self.assets_written.extend(crate::files::written_paths(r).into_iter().filter(|p| p.starts_with("assets/")));
                }
            }
            fs.extend(failed);
            // A change wins over the watch's own "ok" in the same input.
            fs.extend(events);
            if !fs.is_empty() {
                input["fs"] = Value::Object(fs);
            }
        }
    }

    /// Save effects are handled here, so restarts see the new slots. Returns
    /// the other effects.
    fn apply_saves(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (saves, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(|e| e.get("save").is_some() || e.get("_save").is_some());
        for e in &saves {
            match self.saves.apply(e) {
                Ok(slot) => self.platform.saved(&slot, self.saves.slots.get(&slot)),
                Err(err) => eprintln!("{err:#}"),
            }
        }
        rest
    }

    /// Apply the physics effects among fx to the world, and return them.
    fn apply_physics(&mut self, fx: &[Value]) -> Vec<Value> {
        let pfx: Vec<Value> = fx.iter().filter(|e| Physics::is_effect(e)).cloned().collect();
        for p in self.physics.apply(&pfx) {
            eprintln!("{p}");
        }
        pfx
    }

    fn run_step(&mut self, src: &str, what: &str) -> Result<Vec<Value>, YsError> {
        self.run_call(&Call::Eval(src.to_string()), what)
    }

    fn run_call(&mut self, call: &Call, what: &str) -> Result<Vec<Value>, YsError> {
        let started = self.platform.now();
        let r = self.run(call);
        self.ys_time = self.platform.now().saturating_sub(started);
        self.take_step(r, what)
    }

    fn take_step(&mut self, r: Result<Value, YsError>, what: &str) -> Result<Vec<Value>, YsError> {
        let mut r = r.map_err(|e| {
            // ysc names the line of each function an error passed through,
            // as a line of the loaded source: name the game file and its own
            // line.
            YsError(format!("{what}(): {}", self.source_map.fix_sites(&e.0)))
        })?;
        self.state_cache = None;
        self.has_state = true;
        self.view = View::Json(match r.get_mut("view").map(Value::take) {
            Some(Value::Array(a)) => a,
            Some(Value::Null) | None => Vec::new(),
            Some(other) => vec![other],
        });
        Ok(match r.get_mut("fx").map(Value::take) {
            Some(Value::Array(a)) => a,
            _ => Vec::new(),
        })
    }

    fn take_step_ysc(&mut self, r: Result<YscValue, YsError>, what: &str) -> Result<Vec<Value>, YsError> {
        let r = r.map_err(|e| YsError(format!("{what}(): {}", self.source_map.fix_sites(&e.0))))?;
        self.state_cache = None;
        self.has_state = true;
        let YscValue::Map(m) = &r else {
            self.view = View::default();
            return Ok(Vec::new());
        };
        // The renderer reads the view as it is (src/view.rs), no JSON.
        self.view = match m.get(&self.ysc_keys.view) {
            Some(v) => View::Ysc(v.clone()),
            None => View::default(),
        };
        Ok(match m.get(&self.ysc_keys.fx) {
            Some(v) => match ysc_to_json(v) {
                Value::Array(a) => a,
                _ => Vec::new(),
            },
            None => Vec::new(),
        })
    }

    /// Read the scene and prefab files again. When they changed and the game
    /// has a state, the change waits for the next update as input.scene-edit.
    /// Returns false when a file is bad (then `error` says which).
    fn refresh_scenes(&mut self) -> bool {
        self.scenes_stamp = scenes::stamp(&*self.platform, &self.dir);
        match Scenes::read(&*self.platform, &self.dir) {
            Ok(new) => {
                if self.scene_error {
                    self.scene_error = false;
                    self.error = None;
                }
                if let Some(edit) = self.scenes.diff(&new) {
                    // Online games share every input, so a local file
                    // change can't go in; they see it on the next start.
                    if self.has_state && self.net.is_null() {
                        match &mut self.scene_edit {
                            Some(old) => scenes::merge_edits(old, edit),
                            None => self.scene_edit = Some(edit),
                        }
                    }
                }
                self.scenes = new;
                true
            }
            Err(e) => {
                // The prefix gives the error overlay its own heading.
                self.error = Some(format!("[scene] {e:#}"));
                self.scene_error = true;
                false
            }
        }
    }

    /// Hot reload of scene files: if any changed, read them again. Returns
    /// true when they did. The change reaches the game through
    /// `take_scene_edit`; a bad file pauses the game with an error.
    pub fn poll_scenes(&mut self) -> bool {
        if scenes::stamp(&*self.platform, &self.dir) == self.scenes_stamp {
            return false;
        }
        if self.scene_error {
            // The source never finished loading: let poll_reload do it all.
            self.stamp.clear();
            return false;
        }
        let lang = self.scenes.lang();
        if self.refresh_scenes() && self.scenes.lang() != lang && self.error.is_none() {
            // Strings aren't state: they change at once, online too.
            self.apply_lang();
        }
        if self.error.is_none() {
            // Nor are particles: only pixels change.
            self.refresh_particles();
        }
        true
    }

    /// Is a scene edit waiting for the next update?
    pub fn has_scene_edit(&self) -> bool {
        self.scene_edit.is_some()
    }

    /// The pending scene edit, for the next update's input.scene-edit.
    pub fn take_scene_edit(&mut self) -> Option<Value> {
        self.scene_edit.take()
    }

    /// The last load of the source failed (a YS or data error): a restart
    /// keeps that error rather than running the old code.
    pub fn load_failed(&self) -> bool {
        self.stamp != self.good_stamp
    }

    /// Attempt incremental per-file hot reload on `ysc` while keeping game state.
    /// Returns [`Incremental::Done`] if handled incrementally (including
    /// compile/runtime errors in a single file), [`Incremental::Reload`] when the
    /// whole game must be compiled again (a file added or removed, a removed
    /// definition still in use; the state is kept), or [`Incremental::Restart`]
    /// when a macro changed: code compiled with the old macro can't be trusted.
    fn try_incremental_reload(
        &mut self,
        new_files: &[PathBuf],
        new_stamp: &[(PathBuf, Option<SystemTime>)],
    ) -> Incremental {
        if self.stamp.len() != new_stamp.len()
            || !self
                .stamp
                .iter()
                .zip(new_stamp.iter())
                .all(|((a, _), (b, _))| a == b)
            || self.file_defs.is_empty()
        {
            return Incremental::Reload;
        }
        let mut changed = Vec::new();
        for (i, p) in new_files.iter().enumerate() {
            if new_stamp[i] != self.stamp[i] {
                // A plugin manifest changes what the whole game sees; a
                // WebAssembly plugin's module loads again with the game.
                if p.file_name().is_some_and(|n| n == crate::plugin_manifest::FILE) || p.extension().is_some_and(|e| e == "wasm") {
                    return Incremental::Reload;
                }
                let name = p
                    .strip_prefix(&self.dir)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .replace('\\', "/");
                let text = match self.platform.read_to_string(p) {
                    Ok(t) => t,
                    Err(e) => {
                        self.error = Some(format!("reading {}: {e}", p.display()));
                        self.stamp = new_stamp.to_vec();
                        return Incremental::Done(true);
                    }
                };
                changed.push((name, text));
            }
        }
        if changed.is_empty() {
            return Incremental::Done(false);
        }

        // First pass: inspect all changed files for syntax errors, init changes,
        // or macro changes before mutating the runtime.
        let mut inspected = Vec::with_capacity(changed.len());
        let mut merge_init = false;
        for (name, text) in &changed {
            let info = match gay_ys_host::inspect_defs(text) {
                Ok(info) => info,
                Err(_) => {
                    let err = match gay_ys_host::compile_spanned(text, name) {
                        Err(e) => e.to_string(),
                        Ok(_) => "compile error".to_string(),
                    };
                    self.error = Some(err);
                    self.stamp = new_stamp.to_vec();
                    return Incremental::Done(true);
                }
            };
            // A changed init keeps the state; its new keys are merged in below.
            if let Some(ref new_shape) = info.init_shape
                && self.init_shape.as_ref() != Some(new_shape)
            {
                merge_init = true;
            }
            if self.file_defs.get(name).map(|d| &d.macros) != Some(&info.macros) {
                eprintln!("[reload] full restart: macro changed in {name}");
                return Incremental::Restart;
            }
            inspected.push((name.clone(), text.clone(), info));
        }

        // Second pass: check removed definitions against live references, evaluate each
        // changed file in place, and unbind unreferenced removed definitions.
        for (name, text, info) in inspected {
            let removed: Vec<String> = self
                .file_defs
                .get(&name)
                .map(|old| {
                    old.defs
                        .iter()
                        .filter(|d| {
                            !info.defs.contains(*d)
                                && !self
                                    .file_defs
                                    .iter()
                                    .any(|(other, od)| other != &name && od.defs.contains(*d))
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();

            let ysc = self.ys.ysc();
            if !removed.is_empty() {
                let removed_refs: Vec<&str> = removed.iter().map(String::as_str).collect();
                let refs = ysc.find_var_references(&removed_refs);
                if let Some((caller, target)) = refs.first() {
                    eprintln!("[reload] full reload: removed {target} still referenced by {caller}");
                    return Incremental::Reload;
                }
            }
            if let Err(e) = ysc.eval_file(&name, &text) {
                self.error = Some(e.0);
                self.stamp = new_stamp.to_vec();
                return Incremental::Done(true);
            }
            if !removed.is_empty() {
                let removed_refs: Vec<&str> = removed.iter().map(String::as_str).collect();
                ysc.unbind_vars(&removed_refs);
            }
            if let Some(shape) = info.init_shape.clone() {
                self.init_shape = Some(shape);
            }
            self.file_defs.insert(name, info);
        }

        self.error = None;
        self.refresh_config_and_shaders();
        self.stamp = new_stamp.to_vec();
        self.good_stamp = self.stamp.clone();
        if self.error.is_none() {
            self.redraw_after_reload(merge_init);
        }
        Incremental::Done(true)
    }

    /// After a reload that kept the state: render it with the new view(), or,
    /// when init changed, first add the keys a fresh init(env) has that the
    /// state lacks (driver.ys `engine-merge-init`), so a new field gets its
    /// first value without losing the rest of the state.
    fn redraw_after_reload(&mut self, merge_init: bool) {
        let r = if merge_init {
            self.run_call(&Call::Fn("engine-merge-init-env", vec![self.env()]), "init")
        } else {
            self.run_step("!ys-0\n=>: engine-redraw()\n", "view")
        };
        if let Err(e) = r {
            self.error = Some(e.0);
        }
    }

    /// Hot reload: if main.ys, a `src/*.ys` or a plugin's file changed (or one was
    /// added or removed), recompile and keep the current state. Returns true
    /// when a reload happened.
    pub fn poll_reload(&mut self) -> bool {
        let new_files = watched(&*self.platform, &self.dir);
        let new_stamp = stamp(&*self.platform, &new_files);
        if new_stamp == self.stamp {
            return false;
        }
        let old_init = self.init_shape.clone();
        if self.has_state && !self.load_failed() {
            match self.try_incremental_reload(&new_files, &new_stamp) {
                Incremental::Done(changed) => return changed,
                // Compile the whole game again below, keeping the state.
                Incremental::Reload => {}
                Incremental::Restart => {
                    if !self.reset_runtime() {
                        return true;
                    }
                }
            }
        }
        let had_state = self.has_state;
        if let Err(e) = self.load_source() {
            self.error = Some(e.to_string());
            return true;
        }
        if self.error.is_none() {
            if had_state {
                // Re-render the kept state with the new view(), adding new
                // init keys when init changed.
                let merge = self.init_shape.is_some() && self.init_shape != old_init;
                self.redraw_after_reload(merge);
            } else {
                self.start();
            }
        }
        true
    }

    /// A new runtime for a full restart (a macro changed): the state and the
    /// kept states go with the old one.
    fn reset_runtime(&mut self) -> bool {
        // The profile goes on in the new runtime, keeping what the old one counted.
        let tracing = self.profile_tracing();
        if self.profiling {
            let kept = self.profile_take_all();
            self.profile_kept = Some(kept);
            // The new runtime counts its ticks from 0.
            self.profile_tick = 0;
        }
        // So do the debugger's breakpoints.
        let debug = self.debug_state();
        let breakpoints = (debug["on"] == true).then(|| debug["breakpoints"].clone());
        self.ys = match Ys::open() {
            Ok(y) => y,
            Err(e) => {
                self.error = Some(e.to_string());
                return false;
            }
        };
        if let Some(ms) = self.time_limit {
            self.ys.set_step_limit(ms);
        }
        self.ysc_keys = YscKeyCache::default();
        self.has_state = false;
        self.frames.clear();
        self.kept.clear();
        self.kept_growth.clear();
        self.kept_base = 0;
        self.measure_skipped = 0;
        self.last_growth = 0;
        self.last_kept = None;
        self.state_cache = None;
        self.file_defs.clear();
        self.init_shape = None;
        if self.profiling {
            let y = self.ys.ysc();
            y.profile(true);
            if tracing {
                y.profile_trace(crate::profiler::TRACE_CALLS);
            }
        }
        if let Some(bps) = breakpoints {
            self.debug(&json!({"breakpoints": bps}));
        }
        true
    }

    /// Stop a step (init, an update) that runs longer than `ms` with an
    /// error, instead of after the default 5 s (ysc only; a hosted game's
    /// `time-limit`, src/host.rs).
    pub fn set_time_limit(&mut self, ms: f64) {
        self.time_limit = Some(ms);
        self.ys.set_step_limit(ms);
    }

    /// Evaluate extra YS against the loaded game (used by `gay test`).
    pub fn eval(&self, src: &str) -> Result<Value, YsError> {
        self.ys.eval(src)
    }

    /// Define a native function in the game's runtime (see
    /// `Ysc::define_native`).
    pub fn define_native(&self, name: &'static str, f: gay_ys_host::gay_ys::eval::NativeFn, min_args: u8) {
        self.ys.ysc().define_native(name, f, min_args);
    }

    /// `eval` of a whole program under its own file name (ysc only: its
    /// error places name it, and the game's own places stay as they are).
    pub fn eval_named(&self, name: &str, src: &str) -> Result<Value, YsError> {
        self.ys.eval_named(name, src)
    }

    /// A ysc error's places in the game's joined source, as its files and lines.
    pub fn fix_sites(&self, msg: &str) -> String {
        self.source_map.fix_sites(msg)
    }

    /// The current game state. It lives in YS, so this costs a JSON round
    /// trip the first time after each tick; avoid calling it every frame.
    pub fn state(&mut self) -> &Value {
        if self.state_cache.is_none() {
            let v = if self.has_state {
                self.ys.call("engine-get-state", &[]).unwrap_or_else(|e| {
                    eprintln!("reading state: {e}");
                    Value::Null
                })
            } else {
                Value::Null
            };
            self.state_cache = Some(v);
        }
        self.state_cache.as_ref().unwrap()
    }

    /// Parts of the state, `{name path}` -> `{name value}` (driver.ys
    /// engine-get-paths): a hosting editor reads one entity often without
    /// the whole state crossing as JSON.
    pub fn state_paths(&mut self, paths: &Value) -> Value {
        if !self.has_state {
            return Value::Null;
        }
        self.ys.call("engine-get-paths", std::slice::from_ref(paths)).unwrap_or_else(|e| {
            eprintln!("reading state paths: {e}");
            Value::Null
        })
    }

    /// Replace the state (and redraw it with view()), e.g. to resume from a
    /// saved or earlier state.
    #[allow(dead_code)] // for tools that load states; time travel uses kept states
    pub fn set_state(&mut self, state: &Value) -> Result<(), YsError> {
        // json/load reads a big state about 3x faster than a YS literal.
        let text = serde_json::to_string(&state.to_string()).expect("a string serializes");
        let src = format!("!ys-0\n=>: engine-set-state(ys::v0::json/load({text}))\n");
        self.run_step(&src, "view").map(|_| ())
    }

    /// The desync check: hash the current state (in YS, so it costs one
    /// small eval), keep it as `tick` and forget the one kept as `old`.
    pub fn state_hash(&mut self, tick: u64, old: Option<u64>) -> Option<i64> {
        if !self.has_state || self.error.is_some() {
            return None;
        }
        match self.ys.call("engine-hash", &[json!(tick), old.map_or(Value::Null, |t| json!(t))]) {
            Ok(v) => v.as_i64(),
            Err(e) => {
                eprintln!("hashing the state: {e}");
                None
            }
        }
    }

    /// Rollback: `state_hash` of the state kept as frame `id` (a tick that
    /// is settled while later ticks already ran on guesses).
    pub fn frame_hash(&mut self, id: u64, tick: u64, old: Option<u64>) -> Option<i64> {
        if !self.has_state || self.error.is_some() || !self.frames.contains_key(&id) {
            return None;
        }
        match self.ys.call("engine-hash-frame", &[json!(id), json!(tick), old.map_or(Value::Null, |t| json!(t))]) {
            Ok(v) => v.as_i64(),
            Err(e) => {
                eprintln!("hashing a rollback frame: {e}");
                None
            }
        }
    }

    /// A state hashed by `state_hash` (null once forgotten).
    pub fn hashed_state(&self, tick: u64) -> Value {
        self.ys.eval(&format!("!ys-0\n=>: engine-hashed-state({tick})\n")).unwrap_or(Value::Null)
    }

    /// Keep the current state inside YS for time travel, and return its id.
    /// Only the last `history` kept states are held. update() does this as
    /// part of its own call when `history` is not 0, so it costs nothing extra.
    pub fn keep(&mut self) -> Option<u64> {
        let id = self.next_keep;
        let src = format!("!ys-0\n=>: engine-keep({id} {} nil)\n", self.to_forget());
        match self.ys.eval(&src) {
            Ok(_) => {
                self.kept_now(id);
                self.physics_history.keep(id, &self.physics, None);
                Some(id)
            }
            Err(e) => {
                eprintln!("keeping state: {e}");
                None
            }
        }
    }

    /// The kept id that falls out (as a YS literal) when one more is kept.
    fn to_forget(&self) -> String {
        self.forget_id().map_or("nil".into(), |k| k.to_string())
    }

    /// The kept id that falls out when one more is kept.
    fn forget_id(&self) -> Option<u64> {
        match self.kept.front() {
            Some(&old) if self.kept.len() >= self.history.max(1) => Some(old),
            _ => None,
        }
    }

    fn kept_now(&mut self, id: u64) {
        let growth = self.measure_growth(id);
        if self.kept.len() >= self.history.max(1) {
            self.kept.pop_front();
            self.kept_growth.pop_front();
        }
        self.kept.push_back(id);
        self.kept_growth.push_back(growth);
        self.next_keep = id + 1;
        self.last_kept = Some(id);
    }

    /// Forget the kept states after `id` (time travel resumed from it).
    pub fn forget_after(&mut self, id: u64) {
        let Some(pos) = self.kept.iter().position(|&k| k == id) else { return };
        let gone: Vec<String> = self.kept.drain(pos + 1..).map(|k| k.to_string()).collect();
        self.kept_growth.truncate(pos + 1);
        self.physics_history.forget_after(id);
        if !gone.is_empty() {
            let src = format!("!ys-0\n=>: engine-forget([{}])\n", gone.join(" "));
            if let Err(e) = self.ys.eval(&src) {
                eprintln!("forgetting kept states: {e}");
            }
        }
    }

    /// Forget all time-travel kept states (e.g. after a hosted restart or recall).
    pub fn clear_history(&mut self) {
        let gone: Vec<String> = self.kept.drain(..).map(|k| k.to_string()).collect();
        self.kept_growth.clear();
        self.kept_base = 0;
        self.last_kept = None;
        self.physics_history = physics::History::default();
        if !gone.is_empty() {
            let src = format!("!ys-0\n=>: engine-forget([{}])\n", gone.join(" "));
            if let Err(e) = self.ys.eval(&src) {
                eprintln!("forgetting kept states: {e}");
            }
        }
    }

    /// Go back to a kept state (time travel): make it current, set the tick,
    /// and render it with view(). No effects run.
    pub fn restore(&mut self, kept: u64, tick: u64) {
        self.tick = tick;
        self.error = None;
        self.picks.clear();
        self.fs_requests.clear();
        self.http.settle();
        self.sources.settle();
        self.notify.reset();
        if let Some(p) = self.physics_history.restore(kept) {
            self.physics = p;
        }
        if let Err(e) = self.run_step(&format!("!ys-0\n=>: engine-recall({kept})\n"), "view") {
            self.error = Some(e.0);
        }
    }

    /// Keep the current state inside YS under `id`, outside the time-travel
    /// history (a hosted game's Play/Stop); `recall` goes back to it. The
    /// caller keeps the physics world and tick that go with it.
    pub fn keep_as(&mut self, id: u64) -> Result<(), YsError> {
        self.ys.eval(&format!("!ys-0\n=>: engine-keep({id} nil nil)\n")).map(|_| ())
    }

    /// Make the state kept with `keep_as(id)` current again, with the
    /// physics world and tick kept with it, and render it with view().
    pub fn recall(&mut self, id: u64, tick: u64, physics: Physics) {
        self.tick = tick;
        self.picks.clear();
        self.physics = physics;
        if let Err(e) = self.run_step(&format!("!ys-0\n=>: engine-recall({id})\n"), "view") {
            self.error = Some(e.0);
        }
    }

    //------------------------------------------------------------ rollback

    /// Rollback: keep the current tick as frame `id` (the caller's choice,
    /// usually the network tick): the YS state (in driver.ys
    /// `engine-frames`, sharing structure with the states around it) and
    /// the engine-side state the next update depends on: the tick, the
    /// physics world, a `tick-rate` change and a `locale` choice. A frame
    /// kept under an id that is already taken replaces it.
    pub fn snap(&mut self, id: u64) -> Result<(), YsError> {
        self.call_id("engine-snap", id)?;
        self.frames.insert(
            id,
            Frame {
                tick: self.tick,
                physics: self.physics.clone(),
                rate_override: self.rate_override,
                tick_rate: self.config.tick_rate,
                locale_choice: self.locale_choice.clone(),
            },
        );
        Ok(())
    }

    /// Rollback: make frame `id` current again, without rendering it (the
    /// re-simulated ticks after it are not shown either; `render` draws
    /// the state once they are done). The frame stays kept.
    pub fn load(&mut self, id: u64) -> Result<(), YsError> {
        let Some(f) = self.frames.get(&id).cloned() else {
            return Err(YsError(format!("rollback frame {id} is not kept")));
        };
        self.call_id("engine-load", id)?;
        self.tick = f.tick;
        self.physics = f.physics;
        self.rate_override = f.rate_override;
        self.config.tick_rate = f.tick_rate;
        if f.locale_choice != self.locale_choice {
            self.locale_choice = f.locale_choice;
            self.apply_lang();
        }
        self.state_cache = None;
        self.picks.clear();
        Ok(())
    }

    /// Rollback: forget frames (ticks every machine has confirmed).
    pub fn drop_frames(&mut self, ids: &[u64]) {
        let ids: Vec<u64> = ids.iter().copied().filter(|id| self.frames.remove(id).is_some()).collect();
        if ids.is_empty() {
            return;
        }
        if let Err(e) = self.ys.call("engine-drop-frames", &[json!(ids)]) {
            eprintln!("forgetting rollback frames: {e}");
        }
    }

    /// Forget every rollback frame (the game starts over).
    fn drop_all_frames(&mut self) {
        let ids: Vec<u64> = self.frames.keys().copied().collect();
        self.drop_frames(&ids);
    }

    /// Call a driver function that takes one id and returns nothing.
    fn call_id(&mut self, name: &str, id: u64) -> Result<(), YsError> {
        let id = i64::try_from(id).map(YscValue::Int).unwrap_or(YscValue::Float(id as f64));
        self.ys.ysc().call_values(name, &[id]).map(|_| ())
    }

    /// Rollback: one update without `view` (a predicted or re-simulated
    /// tick). As in `update`, the physics world steps first and the game
    /// sees its report as input.physics, and `physics`, `tick-rate` and
    /// `locale` effects are applied, since they are part of a frame. Saves
    /// are not: they come back with the other effects, for the caller to
    /// apply once every machine has confirmed the tick (net::fx_class).
    /// Nothing is kept for time travel, and the view stays the last one
    /// rendered.
    pub fn advance(&mut self, input: &Value) -> Vec<Value> {
        if self.error.is_some() || !self.has_state {
            return Vec::new();
        }
        let dt = input.get("dt").and_then(Value::as_f64).unwrap_or(0.0);
        let report = self.physics.tick(dt);
        let started = self.platform.now();
        let traced = self.trace_start();
        let res: Result<Vec<Value>, YsError> = {
            let mut yin = match input {
                Value::Object(o) => YscValue::map(from_json_object_interned(o, &mut self.ysc_keys)),
                other => from_json_interned(other, &mut self.ysc_keys),
            };
            if let Some(report) = &report
                && let YscValue::Map(m) = &mut yin
            {
                let v = crate::load::trusted_json(report)
                    .map(|v| from_json_interned(&v, &mut self.ysc_keys))
                    .unwrap_or(YscValue::Nil);
                std::rc::Rc::make_mut(m).insert(self.ysc_keys.physics.clone(), v);
            }
            self.ys.ysc().call_values("engine-advance", &[yin])
                .map_err(|e| YsError(format!("update(): {}", self.source_map.fix_sites(&e.0))))
                .map(|r| match &r {
                    YscValue::Map(m) => match m.get(&self.ysc_keys.fx).map(ysc_to_json) {
                        Some(Value::Array(a)) => a,
                        _ => Vec::new(),
                    },
                    _ => Vec::new(),
                })
        };
        self.ys_time = self.platform.now().saturating_sub(started);
        self.trace_tick(traced, "advance");
        match res {
            Ok(fx) => {
                self.tick += 1;
                self.state_cache = None;
                crate::memprof::sample(self, false);
                let (picks, fx): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::draw::is_pick);
                self.picks = picks;
                let fx = self.take_fs(fx);
                let fx = self.take_http(fx, false);
                let fx = self.take_sources(fx);
                self.notify.settle();
                let fx = self.take_notify(fx);
                let fx = self.take_secrets(fx);
                let fx = self.apply_tick_rate(fx);
                let fx = self.apply_locale(fx);
                self.apply_physics(&fx);
                let fx = if self.init_volume.is_empty() {
                    fx
                } else {
                    std::mem::take(&mut self.init_volume).into_iter().chain(fx).collect()
                };
                fx.into_iter().filter(|e| !Physics::is_effect(e)).collect()
            }
            Err(e) => {
                self.error = Some(e.0);
                Vec::new()
            }
        }
    }

    /// Apply the `save` effects among fx and send the online `http` ones
    /// (rollback: once their tick is confirmed); returns the others.
    pub fn commit_saves(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let fx = self.apply_saves(fx);
        if self.net.is_null() { fx } else { self.send_online_http(fx) }
    }

    /// Run `view` on the current state (after rollback's `load` and
    /// `advance`, which leave the view as it was).
    pub fn render(&mut self) {
        if !self.has_state || self.error.is_some() {
            return;
        }
        let r = self.ys.ysc().call_values("engine-redraw", &[]);
        let r = self.take_step_ysc(r, "view");
        if let Err(e) = r {
            self.error = Some(e.0);
        }
    }

    /// Approximate heap bytes retained by the time-travel history:
    /// one whole state plus what each later state adds on top of the one
    /// kept before it. Kept current tick by tick without walking the
    /// history; 0 without a byte cap (`history_bytes`).
    pub fn kept_bytes(&self) -> usize {
        if self.kept.is_empty() {
            return 0;
        }
        self.kept_base + self.kept_growth.iter().skip(1).sum::<usize>()
    }

    /// How many states the time-travel history holds.
    pub fn kept_count(&self) -> usize {
        self.kept.len()
    }

    /// Approximate heap bytes the current state retains (ysc's estimate,
    /// one walk of the state, no JSON; 0 before init).
    pub fn state_bytes(&self) -> usize {
        self.ys.ysc().global_retained_bytes("engine-current")
    }

    /// Counts of the current state's values and its `top` largest parts
    /// (src/memprof.rs).
    pub fn state_census(&self, top: usize, depth: usize) -> gay_ys_host::gay_ys::census::Census {
        self.ys.ysc().global_census("engine-current", top, depth).unwrap_or_default()
    }

    /// Bytes retained by everything in `engine-kept`, walked in full with
    /// shared maps counted once. Slow on big histories: for tests and
    /// checks of the `kept_bytes` estimate.
    #[cfg(test)]
    pub fn kept_bytes_walk(&self) -> usize {
        self.ys.ysc().global_retained_bytes("engine-kept")
    }

    /// What the state just kept as `id` adds on top of the newest one kept
    /// before it, and every `BASE_EVERY` keeps the size of a whole state.
    ///
    /// Walking a big state costs most of a tick, so the growth is measured
    /// only every `measure_every` keeps: 1 while a measure is cheap, more
    /// (up to `MAX_EVERY`) as it gets dearer. The keeps in between take the
    /// last measured growth as their estimate; the next measure corrects the
    /// running total from then on (`kept_bytes` sums the per-state numbers).
    fn measure_growth(&mut self, id: u64) -> usize {
        const BASE_EVERY: u64 = 64;
        const MAX_EVERY: u64 = 16;
        /// A measure dearer than this makes the next ones rarer.
        const CHEAP: Duration = Duration::from_micros(300);
        if self.history_bytes == 0 {
            return 0;
        }
        let key = YscValue::Int(id as i64);
        let base_due = self.kept_base == 0 || self.kept.is_empty() || id.is_multiple_of(BASE_EVERY);
        let prev = self.kept.back().map(|&p| YscValue::Int(p as i64));
        if prev.is_some() && !base_due && self.measure_skipped + 1 < self.measure_every {
            self.measure_skipped += 1;
            return self.last_growth;
        }
        let y = self.ys.ysc();
        let base = base_due.then(|| y.global_entry_bytes("engine-kept", &key, None));
        let t1 = self.platform.now();
        let growth = match prev {
            Some(p) => y.global_entry_bytes("engine-kept", &key, Some(&p)),
            None => 0,
        };
        let cost = self.platform.now().saturating_sub(t1);
        if let Some(b) = base {
            self.kept_base = b;
        }
        self.measure_skipped = 0;
        self.last_growth = growth;
        self.measure_every = (cost.as_nanos().div_ceil(CHEAP.as_nanos()) as u64).clamp(1, MAX_EVERY);
        growth
    }

    /// Oldest kept state id currently held for time travel.
    pub fn oldest_kept(&self) -> Option<u64> {
        self.kept.front().copied()
    }

    /// Drop oldest kept states until `kept_bytes() <= history_bytes` (keeping at least 1).
    pub fn trim_history_to_bytes(&mut self) {
        if self.history_bytes == 0 || self.kept.len() <= 1 {
            return;
        }
        let mut total = self.kept_bytes();
        let mut gone = Vec::new();
        while self.kept.len() > 1 && total > self.history_bytes {
            let Some(old) = self.kept.pop_front() else { break };
            self.kept_growth.pop_front();
            // The new oldest state now stands as the whole one (kept_base).
            total -= self.kept_growth.front().copied().unwrap_or(0);
            gone.push(old.to_string());
        }
        if gone.is_empty() {
            return;
        }
        let src = format!("!ys-0\n=>: engine-forget([{}])\n", gone.join(" "));
        if let Err(e) = self.ys.eval(&src) {
            eprintln!("forgetting kept states: {e}");
        }
        if let Some(&oldest) = self.kept.front() {
            self.physics_history.trim(oldest);
        }
    }

    /// Is ysc's profiler on?
    pub fn profiling(&self) -> bool {
        self.profiling
    }

    /// `--profile`'s line on the time-travel history: its share of the
    /// updates (measuring the kept states' bytes and trimming them).
    pub fn history_line(&self) -> String {
        if self.history == 0 {
            return "history: off".into();
        }
        let ms = self.hist_total.as_secs_f64() * 1000.0 / self.tick.max(1) as f64;
        format!(
            "history: {ms:.3} ms per update (measuring and trimming), {} states kept, about {} KB",
            self.kept.len(),
            self.kept_bytes() / 1024
        )
    }

    /// Turn ysc's profiler on (from zero) or off.
    pub fn profile(&mut self, on: bool) {
        self.profile_kept = None;
        self.profile_tick = self.tick;
        self.hist_total = Duration::ZERO;
        self.ys.ysc().profile(on);
        self.profiling = on;
        self.mem.set(on);
    }

    /// Turn ysc's debugger on, change it, or turn it off, and answer its
    /// state (gay_ys_host::Instance::debug; breakpoints name the game's files).
    pub fn debug(&mut self, cfg: &Value) -> Value {
        let y = self.ys.ysc();
        let mut cfg = cfg.clone();
        if let Value::Object(m) = &mut cfg {
            m.insert("places".into(), self.debug_places());
        }
        y.debug(&cfg)
    }

    /// Where the game's files and the prelude's modules are in the
    /// runtime's programs, for the debugger.
    fn debug_places(&self) -> Value {
        let mut out: Vec<Value> =
            self.source_map.0.iter().map(|(name, start, len, header)| json!(["ys", name, start, len, header])).collect();
        let mut start = 2;
        for (file, src, _) in PRELUDE_DOCS {
            let len = src.lines().count();
            out.push(json!(["prelude", format!("prelude/{file}"), start, len, 0]));
            start += len;
        }
        Value::Array(out)
    }

    /// Is the game paused in the debugger (updates do nothing until a step
    /// or continue resumes it)?
    pub fn debug_paused(&self) -> bool {
        self.ys.ysc().debug_paused()
    }

    pub fn debug_state(&self) -> Value {
        self.ys.ysc().debug_state()
    }

    /// Step through the recording ("into", "over", "out", "back",
    /// "continue"; "pause" when running stops at the next tick).
    pub fn debug_step(&mut self, how: &str) -> Value {
        self.ys.ysc().debug_step(how)
    }

    /// A local at the current stop, down `path`.
    pub fn debug_value(&self, name: &str, path: &Value) -> Option<Value> {
        self.ys.ysc().debug_value(name, path)
    }

    /// What the profiler counted since it was turned on or last taken (see
    /// `crate::profiler::Row`), with each place in the game's own files or
    /// the prelude's modules.
    #[cfg(test)]
    pub fn profile_take(&mut self) -> Vec<crate::profiler::Row> {
        self.profile_take_all().rows
    }

    /// Everything the profiler counted since it was turned on or last
    /// taken: the rows, the call tree and the timeline (see
    /// `crate::profiler::Profile`), with places in the game's files.
    pub fn profile_take_all(&mut self) -> crate::profiler::Profile {
        let all = self.ys.ysc().profile_take_all();
        let mut p = crate::profiler::Profile::from_json(&all, |file, line| match file {
            "ys" => self
                .source_map
                .map_line(line as i64)
                .map(|(f, l)| (f.to_string(), l as u32)),
            "prelude" => crate::profiler::prelude_place(line),
            _ => None,
        });
        // A full restart starts the ticks again from 0.
        p.ticks = self
            .tick
            .checked_sub(self.profile_tick)
            .unwrap_or(self.tick);
        self.profile_tick = self.tick;
        match self.profile_kept.take() {
            Some(kept) => kept.merge(p),
            None => p,
        }
    }

    /// While profiling, also record a timeline of the calls and ticks (the
    /// last `crate::profiler::TRACE_CALLS` calls), or stop. False when the
    /// profiler is off.
    pub fn profile_trace(&mut self, on: bool) -> bool {
        self.profiling && self.ys.ysc().profile_trace(if on { crate::profiler::TRACE_CALLS } else { 0 })
    }

    pub fn profile_tracing(&self) -> bool {
        self.profiling && self.ys.ysc().profile_tracing()
    }

    /// The profiler's clock while it records a timeline, for
    /// [`Game::trace_tick`].
    fn trace_start(&self) -> Option<f64> {
        if !self.profiling {
            return None;
        }
        let y = self.ys.ysc();
        y.profile_tracing().then(|| y.profile_now())
    }

    /// Mark the tick that started at `start` on the timeline.
    fn trace_tick(&self, start: Option<f64>, what: &str) {
        if let Some(t0) = start {
            self.ys.ysc().profile_span(format!("{what} {}", self.tick + 1), t0);
        }
    }

    /// "ysc <version>", for the start-up line and recordings (a recording
    /// made on 0.2's libys says "libys"; replaying it warns).
    pub fn runtime_version(&self) -> String {
        self.ys.version()
    }
}

/// The names the prelude defines (worked out once, when a game has plugins).
fn prelude_defs() -> &'static std::collections::HashSet<String> {
    static DEFS: std::sync::OnceLock<std::collections::HashSet<String>> = std::sync::OnceLock::new();
    DEFS.get_or_init(|| {
        gay_ys_host::inspect_defs(&format!("!ys-0\n{PRELUDE}=>: nil\n")).map(|d| d.defs).unwrap_or_default()
    })
}

/// The game's own hooks: a plugin that defines one replaces the game's.
const HOOKS: &[&str] = &["init", "update", "view", "config", "scene-edited"];

/// Plugin files (`plugins/<name>/...`, the game's own or built-in, the
/// keys of `defs`) that define a name the prelude, another plugin or the
/// game's hooks already use: they share one namespace, so the later
/// definition would silently win (docs/plugins.md, "Names"). Returns the
/// warnings (the prelude's names and the hooks) and the error: two plugins
/// defining one name stop the game. A game's own files may replace prelude
/// names on purpose, so only plugins are checked.
pub fn plugin_clashes(prelude: &std::collections::HashSet<String>, defs: &HashMap<String, gay_ys_host::FileDefs>) -> (Vec<String>, Option<String>) {
    let plugin_of = |file: &str| {
        file.strip_prefix("plugins/").and_then(|r| r.split_once('/')).map(|(p, _)| p.to_string())
    };
    let mut files: Vec<(&String, String)> = defs.keys().filter_map(|f| plugin_of(f).map(|p| (f, p))).collect();
    files.sort();
    let mut seen: HashMap<&str, (&str, &str)> = HashMap::new();
    let mut out = Vec::new();
    let mut error = None;
    for (file, plugin) in &files {
        let mut names: Vec<&String> = defs[*file].defs.iter().collect();
        names.sort();
        for name in names {
            if HOOKS.contains(&name.as_str()) {
                out.push(format!("{file} defines {name}, the game's own hook: rename it (prefix it with {plugin}-)"));
            } else if prelude.contains(name) {
                out.push(format!("{file} defines {name}, which the prelude has too: it replaces the prelude's for the whole game; prefix it with {plugin}-"));
            } else if let Some((other_file, other)) = seen.get(name.as_str())
                && other != plugin
            {
                error.get_or_insert_with(|| {
                    format!(
                        "{file} and {other_file} both define {name}: plugins {other} and {plugin} share one namespace, so one would replace the other; \
                         each plugin's names take its own prefix ({other}/..., {plugin}/...)"
                    )
                });
            } else {
                seen.entry(name.as_str()).or_insert((file.as_str(), plugin.as_str()));
            }
        }
    }
    (out, error)
}

/// Shift "L<n>" positions in errors back to a test file's line numbers.
#[cfg(test)]
pub fn fix_lines(msg: &str, offset: i64) -> String {
    let mut out = String::new();
    let mut rest = msg;
    while let Some(i) = rest.find('L') {
        out.push_str(&rest[..i + 1]);
        rest = &rest[i + 1..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() && out.len() >= 1 {
            let n: i64 = digits.parse().unwrap_or(0);
            out.push_str(&(n - offset + 1).max(1).to_string());
            rest = &rest[digits.len()..];
        }
    }
    out.push_str(rest);
    format!("main.ys: {out}")
}

/// The game's plugin folders (`plugins/<name>/`), sorted, with their
/// plugin.yaml text when they have one.
fn own_plugins(disk: &dyn Disk, dir: &Path) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> = disk
        .list(&dir.join("plugins"))
        .unwrap_or_default()
        .into_iter()
        .filter(|p| disk.is_dir(p))
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            Some((name, disk.read_to_string(&p.join(crate::plugin_manifest::FILE)).ok()))
        })
        .collect();
    out.sort();
    out
}

/// The plugins the game in `dir` loads, (its own plugins/<name>/ folders,
/// built-in plugins): what config `requires:` in its main.ys names, and
/// what those require (src/plugin_manifest.rs `wanted`). A folder nothing
/// requires isn't loaded.
pub fn wanted_plugins(disk: &dyn Disk, dir: &Path) -> (Vec<String>, Vec<String>) {
    wanted_with(disk, dir, PACKAGES)
}

/// [`wanted_plugins`], with who asked for each (src/plugin_manifest.rs
/// `resolve`): `pkg list` and the tools show it.
pub fn resolved_plugins(disk: &dyn Disk, dir: &Path) -> crate::plugin_manifest::Resolved {
    let main = disk.read_to_string(&dir.join("main.ys")).unwrap_or_default();
    crate::plugin_manifest::resolve(&main, &own_plugins(disk, dir), PACKAGES)
}

fn wanted_with(disk: &dyn Disk, dir: &Path, all: &[(&str, &str, &str)]) -> (Vec<String>, Vec<String>) {
    let main = disk.read_to_string(&dir.join("main.ys")).unwrap_or_default();
    crate::plugin_manifest::wanted(&main, &own_plugins(disk, dir), all)
}

/// What stops the game in `dir` before its plugins load, if anything
/// (docs/plugins.md, "Turning plugins on"): a plugins/ folder named like a
/// capability or a native plugin, so `requires:` would mean two things; a
/// `kind: source` or `kind: wasm` plugin, or a native plugin, that only
/// another plugin requires, since a dependency can't start a program or
/// load native code the game didn't ask for; and a plugin `pkg` fetched
/// that has a built-in plugin's name, unless its plugin.yaml says
/// `override: true`. Cycles and versions are `plugin_setup`'s.
pub fn plugin_problem(disk: &dyn Disk, dir: &Path) -> Option<String> {
    use crate::plugin_manifest as pm;
    let main = disk.read_to_string(&dir.join("main.ys")).unwrap_or_default();
    let own = own_plugins(disk, dir);
    let natives = gay_ys_host::plugins::names();
    for (n, _) in &own {
        let what = if crate::capabilities::ALL.contains(&n.as_str()) {
            "capability"
        } else if natives.contains(&n.as_str()) {
            "native plugin"
        } else {
            continue;
        };
        return Some(format!("plugins/{n}/ has the name of the {what} {n}, so requires: [{n}] would mean two things: rename the folder"));
    }
    let r = pm::resolve(&main, &own, PACKAGES);
    let named = pm::requires_in_source(&main);
    let all_local = named.iter().any(|n| n == pm::ALL_LOCAL);
    let askers = |n: &str| r.by.iter().find(|(p, _)| p == n).map(|(_, b)| b.join(", ")).unwrap_or_default();
    let manifest = |n: &str| -> Option<serde_json::Value> {
        let text = match own.iter().find(|(o, _)| o == n) {
            Some((_, t)) => t.clone()?,
            None => PACKAGES.iter().find(|(p, f, _)| *p == n && *f == pm::FILE).map(|(_, _, t)| t.to_string())?,
        };
        pm::parse(n, &text).ok()
    };
    for n in r.local.iter().chain(&r.builtin) {
        let m = manifest(n);
        let kind = m.as_ref().and_then(|m| m.get("kind")).and_then(serde_json::Value::as_str).unwrap_or("ys");
        if (kind == pm::SOURCE || kind == pm::WASM) && !named.contains(n) && !(all_local && r.local.contains(n)) {
            return Some(format!(
                "plugins/{n}/ is kind: {kind}, which loads only when the game asks for it, but only {} requires it: add {n} to config's requires: in main.ys",
                askers(n)
            ));
        }
        let reqs = m.as_ref().and_then(|m| pm::requires_of(n, m.get("requires")).ok()).unwrap_or_default();
        for (d, _) in reqs {
            if natives.contains(&d.as_str()) && !named.contains(&d) && !PACKAGES.iter().any(|(p, _, _)| *p == d) {
                return Some(format!("plugin {n} requires the native plugin {d}, which loads only when the game asks for it: add {d} to config's requires: in main.ys"));
            }
        }
    }
    // A plugin asked for by its full id (bogay.dev/trail) is the one with
    // that id: a folder of that name with another id is someone else's.
    let mut by_id: Vec<(String, String)> = pm::requires_named_in_source(&main).into_iter().filter(|i| pm::parse_id(i).is_ok()).map(|i| (i, pm::BY_GAME.to_string())).collect();
    for n in r.local.iter().chain(&r.builtin) {
        let ids = manifest(n).and_then(|m| pm::requires_with_ids(n, m.get("requires")).ok()).unwrap_or_default();
        by_id.extend(ids.into_iter().filter_map(|(_, _, id)| Some((id?, n.clone()))));
    }
    for (id, asker) in by_id {
        let short = pm::short_name(&id);
        if !r.local.iter().any(|l| l == short) {
            continue;
        }
        let have = manifest(short).and_then(|m| m.get("id").and_then(serde_json::Value::as_str).map(str::to_string));
        if have.as_deref().is_some_and(|h| h != id) {
            return Some(format!(
                "{asker} requires {id}, but plugins/{short}/ is {}: two plugins named {short} can't both be in a game",
                have.unwrap_or_default()
            ));
        }
    }
    let lock = disk.read_to_string(&dir.join("plugins.lock")).ok().and_then(|t| crate::load::load::<crate::load::Yaml>(&t).ok()).map(|y| y.0);
    for n in &r.local {
        let fetched = lock.as_ref().is_some_and(|l| l["packages"].get(n).is_some());
        let overrides = manifest(n).is_some_and(|m| m.get("override") == Some(&serde_json::Value::Bool(true)));
        if fetched && !overrides && PACKAGES.iter().any(|(p, _, _)| p == n) {
            return Some(format!(
                "plugins/{n}/ came from `gay pkg` and has the name of the built-in plugin {n}: a fetched plugin replaces a built-in one only when its plugin.yaml says override: true"
            ));
        }
    }
    None
}

/// The game's plugin folders that config `requires:` doesn't turn on.
pub fn unused_plugins(disk: &dyn Disk, dir: &Path) -> Vec<String> {
    let (local, _) = wanted_plugins(disk, dir);
    own_plugins(disk, dir).into_iter().map(|(n, _)| n).filter(|n| !local.contains(n)).collect()
}

/// The plugins the game in `dir` loads (its own and the built-in ones in
/// `all`) in load order (src/plugin_manifest.rs `plugin_order`; by name
/// when they require each other, which `plugin_setup` reports), and
/// whether its sources load by file name instead (the editor).
fn load_order(disk: &dyn Disk, dir: &Path, all: &[(&str, &str, &str)]) -> (Vec<String>, bool) {
    let main = disk.read_to_string(&dir.join("main.ys")).unwrap_or_default();
    let own = own_plugins(disk, dir);
    let (local, builtin) = crate::plugin_manifest::wanted(&main, &own, all);
    let mut manifests: Vec<(String, String)> = own.into_iter().filter(|(n, _)| local.contains(n)).filter_map(|(n, t)| Some((n, t?))).collect();
    manifests.extend(
        all.iter().filter(|(p, f, _)| *f == crate::plugin_manifest::FILE && builtin.iter().any(|b| b == p) && !local.iter().any(|l| l == p)).map(|(p, _, t)| (p.to_string(), t.to_string())),
    );
    let names: Vec<String> = local.into_iter().chain(builtin).collect();
    let deps = crate::plugin_manifest::deps_of(&manifests);
    let order = crate::plugin_manifest::plugin_order(&names, &deps).unwrap_or_else(|_| {
        let mut n = names.clone();
        n.sort();
        n
    });
    (order, crate::plugin_manifest::by_file_name(&main))
}

/// The plugins the game in `dir` loads, in load order, for the code
/// analysis (`plugin-order` in a `code` request, crates/gay-ys-host/src/code.rs
/// `load_order_in`); None for the editor, which loads by file name.
pub fn plugin_load_order(disk: &dyn Disk, dir: &Path) -> Option<Vec<String>> {
    let (order, by_name) = load_order(disk, dir, PACKAGES);
    (!by_name).then_some(order)
}

/// The prefixes the game in `dir`'s own plugins' public names take, for
/// the lint (`plugin-prefixes` in a `code` request,
/// src/plugin_manifest.rs `prefixes`): its plugins/ folders that it loads.
pub fn plugin_prefixes(disk: &dyn Disk, dir: &Path) -> serde_json::Map<String, serde_json::Value> {
    let (local, _) = wanted_plugins(disk, dir);
    let manifests: Vec<(String, String)> = own_plugins(disk, dir).into_iter().filter_map(|(n, t)| Some((n, t?))).collect();
    crate::plugin_manifest::prefixes(&local, &manifests)
}

/// The game's source files in load order, then main.ys: the
/// `plugins/<name>/*.ys` of the plugins it requires, each plugin after the
/// ones it requires and its files by file name, then `src/*.ys` by file
/// name (docs/plugins.md, "Load order"). The editor, whose `requires:`
/// names `plugins/*`, loads them all by file name instead, src/ first on a
/// tie, so a tool (`60-ruler.ys`) loads after the helpers it uses
/// (`src/40-view.ys`). The prelude comes before them all and the driver
/// after.
pub fn sources(disk: &dyn Disk, dir: &Path) -> Vec<PathBuf> {
    let ys_in = |d: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = disk.list(d).unwrap_or_default();
        v.retain(|p| disk.is_file(p) && p.extension().is_some_and(|x| x == "ys"));
        v
    };
    let mut files = ys_in(&dir.join("src"));
    let (plugins, _) = wanted_plugins(disk, dir);
    for p in &plugins {
        files.extend(ys_in(&dir.join("plugins").join(p)));
    }
    let (order, by_name) = load_order(disk, dir, PACKAGES);
    let rel = |p: &Path| p.strip_prefix(dir).unwrap_or(p).to_string_lossy().replace('\\', "/");
    files.sort_by_key(|p| crate::plugin_manifest::source_key(&rel(p), &order, by_name));
    files.push(dir.join("main.ys"));
    files
}

/// Each manifest, `plugins/<name>/plugin.yaml`, of the plugins the game
/// requires that have one, sorted (src/plugin_manifest.rs).
pub fn plugin_manifests(disk: &dyn Disk, dir: &Path) -> Vec<PathBuf> {
    let (plugins, _) = wanted_plugins(disk, dir);
    plugins.iter().map(|p| dir.join("plugins").join(p).join(crate::plugin_manifest::FILE)).filter(|p| disk.is_file(p)).collect()
}

pub use crate::plugin_manifest::Setup as PluginSetup;

/// Add the code of the built-in plugins that `files` (a game's YS files,
/// by path relative to the game folder) ask for, as plugins/<name>/<file>,
/// and the functions of the game's `kind: wasm` plugins (in `dir`) as
/// stand-in YS files, for code analysis (the Code tool,
/// `gay lsp`, `gay lint`).
#[cfg(not(target_arch = "wasm32"))]
pub fn add_builtin_texts(dir: &Path, files: &mut Vec<(String, String)>) {
    let own: Vec<(String, String)> = own_plugins(&crate::platform::Native, dir).into_iter().filter_map(|(n, t)| Some((n, t?))).collect();
    crate::plugin_manifest::add_builtin_texts(files, &own, PACKAGES);
    let (local, _) = wanted_plugins(&crate::platform::Native, dir);
    let manifests: Vec<(String, String)> = own.into_iter().filter(|(n, _)| local.contains(n)).collect();
    files.extend(crate::plugin_manifest::wasm_stubs(&manifests));
}

/// In the browser the Code tool has no game folder on disk to read the
/// game's own plugins from: only the built-in ones are added.
#[cfg(target_arch = "wasm32")]
pub fn add_builtin_texts(_dir: &Path, files: &mut Vec<(String, String)>) {
    crate::plugin_manifest::add_builtin_texts(files, &[], PACKAGES);
}

/// The fonts of the game in `dir` by name: those in its assets/, and its
/// packages' (the top of each one's assets/) as pack://<pack>/<stem>.
pub fn game_fonts(disk: &dyn Disk, dir: &Path) -> Vec<(String, PathBuf)> {
    let mut fonts = crate::fonts::font_files(disk.list(&dir.join("assets")).unwrap_or_default());
    for (pack, d) in crate::packs::all(disk, dir) {
        let files = crate::fonts::font_files(disk.list(&d.join("assets")).unwrap_or_default());
        fonts.extend(files.into_iter().map(|(n, p)| (format!("{}{pack}/{n}", crate::packs::SCHEME), p)));
    }
    // A package font the game's config replaces measures as the replacement.
    let o = crate::packs::overrides(dir);
    let found: Vec<(String, PathBuf)> = fonts.clone();
    for (name, path) in &mut fonts {
        if let Some(to) = o.get(name)
            && let Some((_, p)) = found.iter().find(|(n, _)| n == to)
        {
            *path = p.clone();
        }
    }
    fonts
}

/// The built-in plugins' names.
pub fn builtin_names() -> Vec<&'static str> {
    let mut v: Vec<&str> = PACKAGES.iter().map(|(p, _, _)| *p).collect();
    v.dedup();
    v
}

/// The game's source files with their text, in load order (see [`sources`]),
/// with the built-in plugins it asks for ([`PACKAGES`], as
/// `plugins/<name>/<file>.ys`) in their place like a plugin of its own,
/// and those plugins' names. main.ys stays last.
pub fn game_texts(disk: &dyn Disk, dir: &Path) -> Result<(Vec<(String, String)>, Vec<String>)> {
    game_texts_with(disk, dir, PACKAGES)
}

fn game_texts_with(disk: &dyn Disk, dir: &Path, all: &[(&str, &str, &str)]) -> Result<(Vec<(String, String)>, Vec<String>)> {
    let mut texts = Vec::new();
    for p in sources(disk, dir) {
        let text = disk.read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
        let name = p.strip_prefix(dir).unwrap_or(&p).to_string_lossy().replace('\\', "/");
        texts.push((name, text));
    }
    let (_, packages) = wanted_with(disk, dir, all);
    if packages.is_empty() {
        return Ok((texts, packages));
    }
    let main = texts.pop();
    for (p, f, t) in all {
        if f.ends_with(".ys") && packages.iter().any(|w| w == p) {
            texts.push((format!("plugins/{p}/{f}"), t.to_string()));
        }
    }
    let (order, by_name) = load_order(disk, dir, all);
    texts.sort_by_key(|(n, _)| crate::plugin_manifest::source_key(n, &order, by_name));
    texts.extend(main);
    Ok((texts, packages))
}

/// Read and check the game's plugin manifests. `sources` are its source
/// files relative to the game folder (`plugins/<name>/<file>.ys`); a plugin
/// is a folder with .ys files or a manifest. A bad manifest is the error.
pub fn plugin_setup<'a>(disk: &dyn Disk, dir: &Path, sources: impl IntoIterator<Item = &'a str>, packages: &[String]) -> Result<PluginSetup, String> {
    let sources: Vec<String> = sources.into_iter().map(str::to_string).collect();
    let natives = gay_ys_host::plugins::names();
    let others: Vec<&str> = crate::capabilities::ALL.iter().copied().chain(natives.iter().copied()).collect();
    crate::plugin_manifest::setup(&sources, &package_manifests(disk, dir, packages)?, &others)
}

/// The `exports:` of each package that has one, from its manifest text
/// ((name, text), as [`package_manifests`] gives them), plus the old paths
/// of its `renamed:`, which aren't internal files but moved public ones.
pub fn package_exports(manifests: &[(String, String)]) -> Vec<(String, Vec<String>)> {
    manifests
        .iter()
        .filter_map(|(n, t)| {
            let v = crate::plugin_manifest::parse(n, t).ok()?;
            let mut ex = crate::pack_exports::exports_of(n, v.get("exports")).ok()??;
            // An old address in `renamed:` already warns when it's read
            // (src/pack_override.rs), with the new address to use instead.
            ex.extend(crate::plugin_manifest::renamed_of(n, v.get("renamed")).unwrap_or_default().into_iter().map(|(old, _)| old));
            Some((n.clone(), ex))
        })
        .collect()
}

/// The manifests of the game's packages, (name, text): the built-in
/// packages it loads (`packages`), then its plugins that have one.
pub fn package_manifests(disk: &dyn Disk, dir: &Path, packages: &[String]) -> Result<Vec<(String, String)>, String> {
    let mut manifests: Vec<(String, String)> = PACKAGES
        .iter()
        .filter(|(p, f, _)| *f == crate::plugin_manifest::FILE && packages.iter().any(|w| w == p))
        .map(|(p, _, t)| (p.to_string(), t.to_string()))
        .collect();
    for p in plugin_manifests(disk, dir) {
        let Some(name) = p.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()) else { continue };
        let text = disk.read_to_string(&p).map_err(|e| format!("reading plugins/{name}/{}: {e}", crate::plugin_manifest::FILE))?;
        manifests.push((name, text));
    }
    Ok(manifests)
}

/// The files a hot reload watches: the sources (`sources`), then the
/// plugins' manifests, then the modules of the `kind: wasm` plugins.
fn watched(disk: &dyn Disk, dir: &Path) -> Vec<PathBuf> {
    let mut files = sources(disk, dir);
    let manifests = plugin_manifests(disk, dir);
    let texts: Vec<(String, String)> = manifests
        .iter()
        .filter_map(|p| Some((p.parent()?.file_name()?.to_string_lossy().into_owned(), disk.read_to_string(p).ok()?)))
        .collect();
    files.extend(manifests);
    for (name, spec) in crate::plugin_manifest::wasm_plugins(&texts) {
        files.push(dir.join("plugins").join(name).join(spec.module));
    }
    files
}

/// A `kind: wasm` plugin's functions as the runtime takes them.
pub fn wasm_functions(spec: &crate::plugin_manifest::WasmSpec) -> Vec<gay_ys_host::WasmFunction> {
    spec.functions
        .iter()
        .map(|f| gay_ys_host::WasmFunction { export: f.export.clone(), name: f.name.clone(), args: f.args.clone(), doc: f.doc.clone() })
        .collect()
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
mod tests {
    use super::*;

    #[test]
    fn requires_loads_built_in_packages_among_the_sources() {
        let dir = std::env::temp_dir().join(format!("gay-builtins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("plugins/grid")).unwrap();
        std::fs::write(dir.join("main.ys"), "!ys-0\ndefn config():\n  =>:: {requires: [physics, hex, grid]}\n").unwrap();
        std::fs::write(dir.join("src/10-game.ys"), "!ys-0\n").unwrap();
        std::fs::write(dir.join("plugins/grid/05-grid.ys"), "!ys-0\n").unwrap();
        let all: &[(&str, &str, &str)] = &[
            ("hex", "05-hex.ys", "!ys-0\ndefn hex-a(): 1\n"),
            ("hex", "plugin.yaml", "name: hex\nrequires: [axial]\n"),
            ("axial", "01-axial.ys", "!ys-0\n"),
            ("grid", "02-grid.ys", "!ys-0\n"),
            ("noise", "03-noise.ys", "!ys-0\n"),
        ];
        let (texts, packages) = game_texts_with(&crate::platform::Native, &dir, all).unwrap();
        let names: Vec<&str> = texts.iter().map(|(n, _)| n.as_str()).collect();
        // hex and the axial it requires; grid is the game's own plugin; noise isn't asked for.
        assert_eq!(packages, ["axial", "hex"]);
        // By file name, as src/ and plugins/ files already load.
        assert_eq!(names, ["plugins/axial/01-axial.ys", "plugins/grid/05-grid.ys", "plugins/hex/05-hex.ys", "src/10-game.ys", "main.ys"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A window applies init's mesh effects when it opens, before any update, so the first
    /// frame finds the meshes (#551); the other init effects wait for the first update.
    #[test]
    fn init_meshes_come_out_for_the_window() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("games/mesh-terrain");
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.init_volume.push(json!({"volume": 0.5}));
        let made = game.take_init_meshes();
        assert_eq!(made.len(), 1, "{made:?}");
        assert_eq!(made[0]["mesh-make"], "terrain");
        assert_eq!(game.init_volume, [json!({"volume": 0.5})]);
        assert!(game.take_init_meshes().is_empty());
    }

    #[test]
    fn plugins_that_reuse_a_name_are_warned_about_or_stopped() {
        let file = |names: &[&str]| gay_ys_host::FileDefs { defs: names.iter().map(|n| n.to_string()).collect(), ..Default::default() };
        let mut defs = HashMap::new();
        defs.insert("main.ys".to_string(), file(&["update", "clamp"]));
        defs.insert("src/10-a.ys".to_string(), file(&["trail-push"]));
        defs.insert("plugins/trail/05-trail.ys".to_string(), file(&["trail-push", "clamp", "view"]));
        defs.insert("plugins/zap/05-zap.ys".to_string(), file(&["trail-push", "zap-go"]));
        defs.insert("plugins/zap/06-more.ys".to_string(), file(&["zap-go"]));
        // A built-in plugin is checked as a plugin.
        defs.insert("plugins/hex/05-hex.ys".to_string(), file(&["hex-a"]));
        let prelude: std::collections::HashSet<String> = ["clamp".to_string()].into();
        let (w, e) = plugin_clashes(&prelude, &defs);
        assert_eq!(w.len(), 2, "{w:#?}");
        assert!(w[0].contains("plugins/trail/05-trail.ys defines clamp, which the prelude has too"), "{}", w[0]);
        assert!(w[1].contains("defines view, the game's own hook"), "{}", w[1]);
        let e = e.unwrap_or_default();
        assert!(e.contains("plugins/zap/05-zap.ys and plugins/trail/05-trail.ys both define trail-push") && e.contains("(trail/..., zap/...)"), "{e}");
        // The real prelude reads.
        assert!(prelude_defs().contains("clamp"));
    }

    #[test]
    fn particle_warnings_leave_the_registry() {
        let mut r = json!({"fire": {"spawn": [], "warnings": ["warning: unknown key \"glow\""]}, "bad": {"error": "x"}});
        print_particle_warnings(&mut r);
        assert_eq!(r, json!({"fire": {"spawn": []}, "bad": {"error": "x"}}));
    }

    #[test]
    fn header_and_lines() {
        assert_eq!(strip_header("!ys-0\na: 1\n"), "a: 1\n");
        assert_eq!(strip_header("a: 1\n"), "a: 1\n");
        let off = 10;
        assert_eq!(fix_lines("error at L15.C3-L17.C1", off), "main.ys: error at L6.C3-L8.C1");
    }

    /// The engine hands the prelude the metrics of games/typeset's font, and
    /// text-width agrees with the advances the renderer uses.
    #[test]
    fn font_metrics_reach_text_width() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("games/typeset");
        let game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        let got = game.ys.eval("!ys-0\n=>: text-width(\"Typeset\" {\"font\" \"outfit\" \"size\" 40})\n").unwrap();
        let font = crate::fonts::load_with(&dir.join("assets/outfit.ttf"), |p| std::fs::read(p)).unwrap();
        let want: f32 = "Typeset".chars().map(|c| crate::fonts::advance(&font, c) * 40.0).sum();
        assert!((got.as_f64().unwrap() as f32 - want).abs() < 0.01, "{got} vs {want}");
        // Reset what this test defined, for tests that run after it.
        game.ys.eval("!ys-0\nengine-fonts =:: {}\n=>: nil\n").unwrap();
    }

    /// A CJK character outfit lacks measures its cell (fonts::cell_advance),
    /// and the prelude's table matches the engine's at every range edge.
    #[test]
    fn missing_cjk_measures_its_cell() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("games/typeset");
        let game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        let font = crate::fonts::load_with(&dir.join("assets/outfit.ttf"), |p| std::fs::read(p)).unwrap();
        let w = |t: &str| game.ys.eval(&format!("!ys-0\n=>: text-width(\"{t}\" {{\"font\" \"outfit\" \"size\" 20}})\n")).unwrap().as_f64().unwrap();
        let a = crate::fonts::advance(&font, 'a') as f64 * 20.0;
        assert!((w("a主人公") - (a + 60.0)).abs() < 0.01, "{}", w("a主人公"));
        assert!((w("ｶﾅ") - 20.0).abs() < 0.01, "{}", w("ｶﾅ"));
        let edges = [
            0x1100, 0x115F, 0x2E80, 0x303E, 0x3041, 0x33FF, 0x3400, 0x4DBF, 0x4E00, 0x9FFF, 0xA960, 0xA97F, 0xAC00, 0xD7A3,
            0xF900, 0xFAFF, 0xFE10, 0xFE19, 0xFE30, 0xFE6F, 0xFF01, 0xFF60, 0xFF61, 0xFFDC, 0xFFE0, 0xFFE6, 0x20000, 0x2FFFD,
            0x30000, 0x3FFFD,
        ];
        let points: Vec<u32> = edges.iter().flat_map(|&e: &u32| [e - 1, e, e + 1]).collect();
        let list = points.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
        let got = game.ys.eval(&format!("!ys-0\n=>: mapv(text-impl-cell [{list}])\n")).unwrap();
        for (i, &n) in points.iter().enumerate() {
            let want = char::from_u32(n).and_then(crate::fonts::cell_advance).map(f64::from);
            assert_eq!(got[i].as_f64(), want, "U+{n:04X}");
        }
        game.ys.eval("!ys-0\nengine-fonts =:: {}\n=>: nil\n").unwrap();
    }

    /// A character a font lacks measures as in its first fallback font that
    /// has it (config `fonts`, #507), else as before.
    #[test]
    fn fallback_fonts_reach_text_width() {
        let dir = std::env::temp_dir().join(format!("gay-font-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        std::fs::copy(root.join("games/typeset/assets/outfit.ttf"), dir.join("assets/outfit.ttf")).unwrap();
        std::fs::copy(root.join("tests/fonts/cjk-test.ttf"), dir.join("assets/cjk.ttf")).unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefn config(): hash-map(\"fonts\" [hash-map(\"name\" \"outfit\" \"fallback\" [\"cjk\"]) \"cjk\"])\n\
             defn init(env): 0\ndefn update(s in): s\ndefn view(s): vector()\n",
        )
        .unwrap();
        let game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.config.font_fallbacks["outfit"], ["cjk"]);
        let w = |t: &str, f: &str| game.ys.eval(&format!("!ys-0\n=>: text-width(\"{t}\" {{\"font\" \"{f}\" \"size\" 20}})\n")).unwrap().as_f64().unwrap();
        let font = crate::fonts::load_with(&dir.join("assets/outfit.ttf"), |p| std::fs::read(p)).unwrap();
        let a = crate::fonts::advance(&font, 'a') as f64 * 20.0;
        // U+4E01 is 0.8 em and U+3041 0.9 em in cjk; outfit has neither.
        assert!((w("a\u{4E01}\u{3041}", "outfit") - (a + 16.0 + 18.0)).abs() < 0.01, "{}", w("a\u{4E01}\u{3041}", "outfit"));
        // Hangul is in neither: its cell, one em, as without a fallback.
        assert!((w("\u{AC00}", "outfit") - 20.0).abs() < 0.01);
        // cjk has no fallback, so 'a' is still its own.
        assert!((w("a", "cjk") - 10.0).abs() < 0.01);
        game.ys.eval("!ys-0\nengine-fonts =:: {}\n=>: nil\n").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_overrides_replace_package_files() {
        let dir = std::env::temp_dir().join(format!("gay-override-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["assets", "prefabs", "plugins/ui/assets", "plugins/ui/prefabs"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(dir.join("plugins/ui/plugin.yaml"), "kind: assets\n").unwrap();
        std::fs::write(dir.join("plugins/ui/assets/blue.png"), b"pack").unwrap();
        std::fs::write(dir.join("assets/my-blue.png"), b"mine").unwrap();
        std::fs::write(dir.join("plugins/ui/prefabs/button.yaml"), "look: pack\n").unwrap();
        std::fs::write(dir.join("plugins/ui/prefabs/panel.yaml"), "look: panel\n").unwrap();
        std::fs::write(dir.join("prefabs/my-button.yaml"), "look: mine\n").unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefn config()::\n  requires: [ui]\n  assets:\n    override:\n      pack://ui/blue: my-blue\n      pack://ui/button: my-button\n      \
             pack://ui/panel: my-panel\n\ndefn init(env)::\n  button:: get(env.prefabs \"pack://ui/button\")\n  \
             panel:: get(env.prefabs \"pack://ui/panel\")\ndefn update(s _): s\ndefn view(_):: []\n",
        )
        .unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["button"]["look"], "mine");
        // No my-panel prefab: the package's stays.
        assert_eq!(game.state()["panel"]["look"], "panel");
        use crate::gpu::Assets;
        let mut a = crate::packs::GameAssets::of(&dir);
        assert_eq!(a.read("pack://ui/blue.png").unwrap(), Some(b"mine".to_vec()));
        crate::packs::set_overrides(&dir, Default::default());
        assert_eq!(a.read("pack://ui/blue.png").unwrap(), Some(b"pack".to_vec()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renamed_package_files_keep_their_old_address() {
        let dir = std::env::temp_dir().join(format!("gay-renamed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["assets", "plugins/ui/assets/ui", "plugins/ui/prefabs"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(dir.join("plugins/ui/plugin.yaml"), "kind: assets\nrenamed:\n  blue: ui/blue\n  button: button2\n").unwrap();
        std::fs::write(dir.join("plugins/ui/assets/ui/blue.png"), b"moved").unwrap();
        std::fs::write(dir.join("plugins/ui/prefabs/button2.yaml"), "look: moved\n").unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefn config():: {requires: [ui]}\ndefn init(env)::\n  button:: get(env.prefabs \"pack://ui/button\")\ndefn update(s _): s\ndefn view(_):: []\n",
        )
        .unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["button"]["look"], "moved");
        use crate::gpu::Assets;
        let mut a = crate::packs::GameAssets::of(&dir);
        assert_eq!(a.read("pack://ui/blue.png").unwrap(), Some(b"moved".to_vec()));
        crate::packs::set_overrides(&dir, Default::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn joined_sources_map_errors_to_their_files() {
        let files = vec![
            ("src/a.ys".to_string(), "!ys-0\nx: 1\ny: 2\n".to_string()),
            ("src/b.ys".to_string(), "z: 3".to_string()),
            ("main.ys".to_string(), "!ys-0\n\nw: 4\n".to_string()),
        ];
        let (body, map) = join_sources(10, &files);
        assert_eq!(body, "x: 1\ny: 2\nz: 3\n\nw: 4\n");
        // Joined lines 11-12 are a.ys 2-3, 13 is b.ys 1, 14-15 main.ys 2-3.
        assert_eq!(map.fix("bad at L12.C1-L13.C2"), "src/a.ys: bad at L3.C1-L1.C2");
        assert_eq!(map.fix("bad at L15.C4"), "main.ys: bad at L3.C4");
        assert_eq!(map.fix("no position"), "main.ys: no position");
        assert_eq!(
            map.fix_sites("boom\n  in a, calling b (L12)\n  in update, calling a (L15)\n  in engine-tick, calling update (L99)"),
            "boom\n  in a, calling b (src/a.ys L3)\n  in update, calling a (main.ys L3)\n  in engine-tick, calling update"
        );
        assert_eq!(
            map.fix_sites("ys:12:3: boom\n  12 | y: 2\n     |   ^\n  in a, calling b (ys:12:3)\n  in engine-tick, calling update (ys:99:1)"),
            "src/a.ys:3:3: boom\n  3 | y: 2\n    |   ^\n  in a, calling b (src/a.ys:3:3)\n  in engine-tick, calling update"
        );
        assert_eq!(
            map.fix("ys:15:4: bad\n  15 | w: 4\n     |    ^"),
            "main.ys:3:4: bad\n  3 | w: 4\n    |    ^"
        );
    }

    /// `src/*.ys` load before main.ys in name order; errors name their file;
    /// editing one hot-reloads the game and keeps its state.
    #[test]
    fn games_can_have_several_files() {
        let dir = std::env::temp_dir().join(format!("gay-multi-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a-base.ys"), "!ys-0\ndefn multi-base(): 40\n").unwrap();
        std::fs::write(dir.join("src/b-more.ys"), "!ys-0\n# uses the file before it\ndefn multi-more(): multi-base() + 2\n").unwrap();
        std::fs::write(dir.join("src/notes.txt"), "not code").unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefn init(env):: {n: 0}\ndefn update(s in): assoc(s \"n\" multi-more())\ndefn view(s): vector()\n",
        )
        .unwrap();
        let names: Vec<String> = sources(&crate::platform::Native, &dir).iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect();
        assert_eq!(names, ["a-base.ys", "b-more.ys", "main.ys"]);
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["n"], 42);

        // A syntax error in a src file names it, with its own line number.
        write_and_bump_mtime(&dir.join("src/b-more.ys"), "!ys-0\n# uses the file before it\ndefn multi-more(): multi-base( + 2\n", 1);
        assert!(game.poll_reload());
        let e = game.error.clone().unwrap_or_default();
        assert!(e.starts_with("src/b-more.ys: ") || e.starts_with("src/b-more.ys:3:"), "{e}");
        // Fixed: the state is kept and the new code runs.
        write_and_bump_mtime(&dir.join("src/b-more.ys"), "!ys-0\ndefn multi-more(): multi-base() + 3\n", 2);
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["n"], 42);
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["n"], 43);
        // A new file is noticed too.
        write_and_bump_mtime(&dir.join("src/c-new.ys"), "!ys-0\ndefn multi-new(): 1\n", 3);
        assert!(game.poll_reload());
        assert!(!game.poll_reload());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A game's plugins/<name>/*.ys files load before its src/*.ys, each
    /// plugin after the ones it requires whatever the file names; plugins()
    /// names them; errors name the plugin's file; adding a plugin
    /// hot-reloads the game.
    #[test]
    fn plugins_load_with_the_game_files() {
        let dir = std::env::temp_dir().join(format!("gay-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("plugins/twice")).unwrap();
        std::fs::create_dir_all(dir.join("plugins/later")).unwrap();
        // A library, a plugin that requires it (its file sorts first by
        // name, but it loads after), and the game's src file using both.
        std::fs::write(dir.join("plugins/twice/50-twice.ys"), "!ys-0\ndefn twice(x): x * 2\n").unwrap();
        std::fs::write(dir.join("plugins/twice/README.md"), "not code").unwrap();
        std::fs::write(dir.join("plugins/later/01-later.ys"), "!ys-0\ndefn plug-more(): twice(20) + 2\n").unwrap();
        std::fs::write(dir.join("plugins/later/plugin.yaml"), "requires: [twice]\n").unwrap();
        std::fs::write(dir.join("src/00-base.ys"), "!ys-0\ndefn plug-base(): plug-more()\n").unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefn config():: {requires: [later]}\ndefn init(env):: {n: 0}\ndefn update(s in): merge(s {\"n\" plug-base() \"plugins\" plugins() \"has\" plugin?(\"twice\") \"not\" plugin?(\"nope\")})\ndefn view(s): vector()\n",
        )
        .unwrap();
        // A folder config doesn't require doesn't load.
        std::fs::create_dir_all(dir.join("plugins/idle")).unwrap();
        std::fs::write(dir.join("plugins/idle/01-idle.ys"), "!ys-0\ndefn twice(x): x * 3\n").unwrap();
        let rel: Vec<String> =
            sources(&crate::platform::Native, &dir).iter().map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/")).collect();
        assert_eq!(rel, ["plugins/twice/50-twice.ys", "plugins/later/01-later.ys", "src/00-base.ys", "main.ys"]);
        assert_eq!(unused_plugins(&crate::platform::Native, &dir), ["idle"]);
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        let s = game.state().clone();
        assert_eq!(s["n"], 42);
        assert_eq!(s["plugins"], json!(["later", "twice"]));
        assert_eq!(s["has"], true);
        assert_eq!(s["not"], false);

        // An error in a plugin names its file and line.
        std::fs::write(dir.join("plugins/later/01-later.ys"), "!ys-0\n\ndefn plug-more(): twice(20 + 2\n").unwrap();
        assert!(game.poll_reload());
        let e = game.error.clone().unwrap_or_default();
        assert!(e.starts_with("plugins/later/01-later.ys: ") || e.starts_with("plugins/later/01-later.ys:3:"), "{e}");

        // A new plugin, once config requires it, is a reload, and the state is kept.
        std::fs::write(dir.join("plugins/later/01-later.ys"), "!ys-0\ndefn plug-more(): twice(20) + 2\n").unwrap();
        std::fs::create_dir_all(dir.join("plugins/extra")).unwrap();
        std::fs::write(dir.join("plugins/extra/x.ys"), "!ys-0\ndefn plug-extra(): 1\n").unwrap();
        let main = std::fs::read_to_string(dir.join("main.ys")).unwrap().replace("[later]", "[later, extra]");
        std::fs::write(dir.join("main.ys"), main).unwrap();
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["plugins"], json!(["extra", "later", "twice"]));

        // Plugins that require each other stop the game, naming the cycle.
        std::fs::write(dir.join("plugins/twice/plugin.yaml"), "requires: [later]\n").unwrap();
        assert!(game.poll_reload());
        let e = game.error.clone().unwrap_or_default();
        assert!(e.contains("later -> twice -> later") && e.contains("require each other"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What stops a game before its plugins load: a folder named like a
    /// capability, a source plugin only a dependency asks for, a fetched
    /// plugin with a built-in's name.
    #[test]
    fn plugin_problems_stop_the_game() {
        let dir = std::env::temp_dir().join(format!("gay-plugin-problems-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let w = |p: &str, t: &str| {
            let f = dir.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, t).unwrap();
        };
        let problem = || plugin_problem(&crate::platform::Native, &dir).unwrap_or_default();
        w("main.ys", "!ys-0\ndefn config():: {requires: [trail]}\n");
        w("plugins/trail/plugin.yaml", "requires: [tool]\n");
        w("plugins/tool/plugin.yaml", "kind: source\nrun: [tool]\n");
        assert!(problem().contains("plugins/tool/ is kind: source") && problem().contains("only trail requires it"), "{}", problem());
        w("main.ys", "!ys-0\ndefn config():: {requires: [trail, tool]}\n");
        assert_eq!(problem(), "");
        w("plugins/physics/a.ys", "!ys-0\n");
        assert!(problem().contains("the name of the capability physics"), "{}", problem());
        std::fs::remove_dir_all(dir.join("plugins/physics")).unwrap();
        // A copy of hex you edit may stand in for the built-in; one pkg fetched may not, unless it says so.
        w("main.ys", "!ys-0\ndefn config():: {requires: [hex]}\n");
        w("plugins/hex/plugin.yaml", "version: \"9.0\"\n");
        assert_eq!(problem(), "");
        w("plugins.lock", "format: 1\npackages:\n  hex: {source: \"path:x\", resolved: x, hash: h}\n");
        assert!(problem().contains("built-in plugin hex") && problem().contains("override: true"), "{}", problem());
        w("plugins/hex/plugin.yaml", "version: \"9.0\"\noverride: true\n");
        assert_eq!(problem(), "");
        // Asked for by full id: the folder of that name must be that plugin.
        w("main.ys", "!ys-0\ndefn config():: {requires: [hex, trail, tool, bogay.dev/rope]}\n");
        w("plugins/rope/plugin.yaml", "id: bogay.dev/rope\n");
        assert_eq!(problem(), "");
        w("plugins/trail/plugin.yaml", "requires: [tool, other.org/rope]\n");
        assert!(problem().contains("trail requires other.org/rope, but plugins/rope/ is bogay.dev/rope"), "{}", problem());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `kind: wasm` plugin's functions are there for the game's code, a new
    /// module is a hot reload that keeps the state, and a bad one stops the
    /// game by its file.
    #[test]
    fn wasm_plugins_load_with_the_game() {
        let dir = std::env::temp_dir().join(format!("gay-wasm-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("plugins/calc")).unwrap();
        let module = |k: i32| {
            wat::parse_str(format!(
                r#"(module (memory (export "memory") 1)
                     (func (export "add_k") (param i32 i32) (result i32) (i32.add (i32.add (local.get 0) (local.get 1)) (i32.const {k}))))"#
            ))
            .unwrap()
        };
        std::fs::write(dir.join("plugins/calc/plugin.yaml"), "kind: wasm\nfunctions:\n  add_k: {args: a b, doc: a + b + k}\n").unwrap();
        std::fs::write(dir.join("plugins/calc/calc.wasm"), module(0)).unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefn config():: {requires: [calc]}\ndefn init(env):: {n: 0}\ndefn update(s in): assoc(s \"n\" calc-add-k(s.n 2) \"kind\" get(plugin-info(\"calc\") \"kind\"))\ndefn view(s): vector()\n",
        )
        .unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["n"], 2);
        assert_eq!(game.state()["kind"], "wasm");

        // A new module: the same functions run the new code; the state stays.
        std::fs::write(dir.join("plugins/calc/calc.wasm"), module(100)).unwrap();
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["n"], 104);

        // A module that isn't one names its file.
        std::fs::write(dir.join("plugins/calc/calc.wasm"), b"nope").unwrap();
        assert!(game.poll_reload());
        let e = game.error.clone().unwrap_or_default();
        assert!(e.starts_with("plugins/calc/calc.wasm: "), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A plugin's plugin.yaml reaches plugin-info, config plugins: reaches
    /// plugin-config, a missing required plugin or a component plugin stops
    /// the game by name, and a manifest edit is a hot reload.
    #[test]
    fn plugin_manifests_and_settings() {
        let dir = std::env::temp_dir().join(format!("gay-plugin-manifests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("plugins/a")).unwrap();
        std::fs::write(dir.join("plugins/a/05-a.ys"), "!ys-0\ndefn a-speed(): get(plugin-config(\"a\") \"speed\" 1)\n").unwrap();
        std::fs::write(dir.join("plugins/a/plugin.yaml"), "version: \"1.2\"\nrequires: [b]\n").unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefn config():: {requires: [a], plugins: {a: {speed: 3}}}\ndefn init(env):: {n: 0}\n\
             defn update(s in): merge(s {\"speed\" a-speed() \"plugins\" plugins() \"a\" plugin-info(\"a\") \"b\" plugin-info(\"b\")})\n\
             defn view(s): vector()\n",
        )
        .unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        let e = game.error.clone().unwrap_or_default();
        assert!(e.contains("plugins/a/plugin.yaml") && e.contains("needs the plugin b"), "{e}");

        // A plugin can be only a manifest; then a has what it requires.
        std::fs::create_dir_all(dir.join("plugins/b")).unwrap();
        std::fs::write(dir.join("plugins/b/plugin.yaml"), "description: Just a manifest\n").unwrap();
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        let s = game.state().clone();
        assert_eq!(s["speed"], 3);
        assert_eq!(s["plugins"], json!(["a", "b"]));
        assert_eq!(s["a"], json!({"name": "a", "version": "1.2", "kind": "ys", "requires": ["b"]}));
        assert_eq!(s["b"]["description"], "Just a manifest");

        // A component plugin is refused by name, and a fix reloads.
        std::fs::write(dir.join("plugins/b/plugin.yaml"), "kind: component\n").unwrap();
        assert!(game.poll_reload());
        let e = game.error.clone().unwrap_or_default();
        assert!(e.contains("plugins/b/plugin.yaml") && e.contains("WebAssembly component"), "{e}");
        std::fs::write(dir.join("plugins/b/plugin.yaml"), "description: Back again\n").unwrap();
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["b"]["description"], "Back again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Scene files reach init as env.scenes, and a change while the game
    /// runs goes through scene-edited before update (src/driver.ys). A bad
    /// file pauses the game until it is fixed, and the fix still arrives.
    #[test]
    fn scene_files_and_live_edits() {
        let dir = std::env::temp_dir().join(format!("gay-scene-edit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("scenes")).unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\n\
             defn init(env)::\n  scene:: get(env.scenes \"level\")\n  prefabs:: env.prefabs\n  edits: 0\n  seen: null\n\
             defn scene-edited(s edit):\n  fx: assoc(s \"scene\" get-in(edit vector(\"scenes\" \"level\")) \"edits\" (s.edits + 1)) {\"log\" \"edited\"}\n\
             defn update(s in): assoc(s \"seen\" get(in \"scene-edit\"))\n\
             defn view(s): vector()\n",
        )
        .unwrap();
        let level = dir.join("scenes/level.yaml");
        std::fs::write(&level, "n: 1\n").unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["scene"], json!({"n": 1}));
        assert_eq!(game.state()["prefabs"], json!({}));
        assert!(!game.poll_scenes());

        std::fs::write(&level, "n: 22\n").unwrap();
        assert!(game.poll_scenes());
        let edit = game.take_scene_edit().expect("an edit waits for the next update");
        assert_eq!(edit, json!({"scenes": {"level": {"n": 22}}, "prefabs": {}, "animations": {}, "tilesets": {}, "particles": {}, "vfx": {}}));
        let fx = game.update(&json!({"dt": 0.0, "scene-edit": edit}));
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(fx, vec![json!({"log": "edited"})]);
        assert_eq!(game.state()["scene"], json!({"n": 22}));
        assert_eq!(game.state()["edits"], 1);
        assert_eq!(game.state()["seen"]["scenes"]["level"]["n"], 22);
        // A plain update doesn't call scene-edited.
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["edits"], 1);

        // A broken file pauses the game; fixing it reloads, and the change
        // still arrives as an edit.
        std::fs::write(&level, "n: [\n").unwrap();
        assert!(game.poll_scenes());
        assert!(game.error.as_deref().unwrap_or("").contains("level.yaml"), "{:?}", game.error);
        std::fs::write(&level, "n: 333\n").unwrap();
        assert!(!game.poll_scenes());
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.take_scene_edit().unwrap()["scenes"]["level"]["n"], 333);
        // A restart sees the files and has nothing left to tell.
        std::fs::remove_file(&level).unwrap();
        assert!(game.poll_scenes());
        game.start();
        assert!(!game.has_scene_edit());
        assert_eq!(game.state()["scene"], Value::Null);

        // Without a scene-edited the edit leaves the state alone (the test
        // game's one now does nothing).
        game.ys.eval("!ys-0\ndefn scene-edited(s edit): s\n=>: nil\n").unwrap();
        let before = game.state().clone();
        game.update(&json!({"dt": 0.0, "scene-edit": {"scenes": {"level": {"n": 4}}, "prefabs": {}}}));
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["scene"], before["scene"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// input.yaml reaches init as env.input ({} without one), and a change
    /// arrives as the "input" of input.scene-edit.
    #[test]
    fn input_file_reaches_env_and_edits() {
        let dir = std::env::temp_dir().join(format!("gay-input-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\n\
             defn init(env)::\n  input:: env.input\n  binds:: input-binds(env)\n\
             defn scene-edited(s edit): assoc(s \"input\" get(edit \"input\"))\n\
             defn update(s in): s\n\
             defn view(s): vector()\n",
        )
        .unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["input"], json!({}));
        assert_eq!(game.state()["binds"]["confirm"], json!(["enter", "space", "pad-a"]));

        let file = dir.join("input.yaml");
        std::fs::write(&file, "format: 1\nactions:\n  jump: [space, pad-a]\n").unwrap();
        assert!(game.poll_scenes());
        let edit = game.take_scene_edit().expect("an edit waits for the next update");
        assert_eq!(edit["input"], json!({"format": 1, "actions": {"jump": ["space", "pad-a"]}}));
        game.update(&json!({"dt": 0.0, "scene-edit": edit}));
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["input"]["actions"]["jump"], json!(["space", "pad-a"]));
        // A restart reads it into env.input, with the saved rebinds over it.
        game.saves.slots.insert("input".into(), json!({"actions": {"jump": ["k"]}}));
        game.start();
        assert_eq!(game.state()["input"]["actions"]["jump"], json!(["space", "pad-a"]));
        assert_eq!(game.state()["binds"]["jump"], json!(["k"]));
        assert_eq!(game.state()["binds"]["left"][0], "left");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A game can't end the engine with System/exit or YS's exit (the
    /// editor and hosts would go with it): System/exit doesn't compile, and
    /// exit stops the game with an error, after a reload too.
    #[test]
    fn games_cannot_exit_the_engine() {
        let dir = std::env::temp_dir().join(format!("gay-no-exit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // ysc has no host interop at all (crates/gay-ys/README.md): a game can't
        // read the environment or the clock.
        let init = "home: x\n  up: true";
        let src = |call: &str| {
            format!(
                "!ys-0\n\
                 defn init(env)::\n  {init}\n\
                 defn update(s in):\n  when (in.tick == 1): {call}\n  =>: s\n\
                 defn view(s): vector()\n"
            )
        };
        for call in ["System/exit(3)", "exit()"] {
            std::fs::write(dir.join("main.ys"), src(call)).unwrap();
            let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
            if call.starts_with("System/") {
                let e = game.error.clone().unwrap_or_default();
                assert!(e.contains("host interop"), "{call}: {e}");
                continue;
            }
            for _ in 0..2 {
                assert!(game.error.is_none(), "{call}: {:?}", game.error);
                assert_eq!(game.state()["up"], true);
                assert!(game.state()["home"].is_string(), "{:?}", game.state());
                game.update(&json!({"dt": 0.0, "tick": 0}));
                assert!(game.error.is_none(), "{call}: {:?}", game.error);
                game.update(&json!({"dt": 0.0, "tick": 1}));
                let e = game.error.clone().unwrap_or_default();
                assert!(e.contains("can't quit the engine"), "{call}: {e}");
                // A reload loads the prelude again: still blocked.
                std::fs::write(dir.join("main.ys"), src(call) + "# again\n").unwrap();
                assert!(game.poll_reload());
                game.start();
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `Math/sin` and friends are host interop, which ysc refuses. Shader bodies
    /// are translated to WGSL, not run, so 90-shader.ys may name them.
    #[test]
    fn prelude_avoids_math_class() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/prelude");
        for e in std::fs::read_dir(&dir).unwrap() {
            let path = e.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if !name.ends_with(".ys") || name == "90-shader.ys" {
                continue;
            }
            for (n, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
                // Skip comments: whole-line ones and the tail after " #".
                if line.trim_start().starts_with('#') {
                    continue;
                }
                let code = line.split(" #").next().unwrap_or("");
                assert!(!code.contains("Math/"), "{name}:{}: use clojure::math/ instead of Math/", n + 1);
            }
        }
    }

    #[test]
    fn config_filter() {
        let linear = |v: Value| Config::from_json(&v).linear;
        assert!(!linear(Value::Null), "nearest by default");
        assert!(!linear(json!({"filter": "nearest"})));
        assert!(linear(json!({"filter": "linear"})));
        assert!(!linear(json!({"filter": "bilinear"})), "unknown: nearest, with a message");
    }

    /// Helpers whose results go into the state must give the same bits on
    /// every machine (docs/prelude/det.md): `clojure::math/sin` and friends
    /// differ between the desktop on ARM and the browser, so an online
    /// dominoes or cubes game (cam3-ray picks where a ball is thrown from)
    /// drifted apart. They use the det- versions instead.
    #[test]
    fn state_helpers_use_det_math() {
        let fns = ["sin", "cos", "tan", "asin", "acos", "atan", "atan2", "exp", "log", "pow", "sinh", "cosh", "tanh"];
        let helpers = [
            "v-from-angle", "camera-follow", "cam3-orbit", "cam3-follow", "cam3-ray", "quat-axis-angle", "quat-from-euler",
            "quat-slerp", "quat-impl-slerp", "v-rotate", "poly-transform", "curve-at", "angle-to", "smooth-damp", "spring-step",
        ];
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/prelude");
        let mut seen = Vec::new();
        for e in std::fs::read_dir(&dir).unwrap() {
            let path = e.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if !name.ends_with(".ys") {
                continue;
            }
            let mut current: Option<String> = None;
            for (n, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
                // A top-level line starts (or ends) a definition.
                if !line.starts_with(' ') && !line.is_empty() {
                    current = line.strip_prefix("defn ").map(|r| r.split(['(', ' ', ':']).next().unwrap_or("").to_string());
                    if current.as_deref().is_some_and(|c| helpers.contains(&c) || c.starts_with("ease-")) {
                        seen.push(current.clone().unwrap());
                    } else {
                        current = None;
                    }
                }
                let Some(f) = &current else { continue };
                let code = line.split(" #").next().unwrap_or("");
                for m in fns {
                    assert!(
                        !code.contains(&format!("clojure::math/{m}(")),
                        "{name}:{}: {f} goes into game states, so use det-{m} (docs/prelude/det.md)",
                        n + 1
                    );
                }
            }
        }
        for h in helpers {
            assert!(seen.iter().any(|s| s == h), "{h} not found in the prelude");
        }
    }

    /// The prelude's own tests (src/prelude/tests).
    #[test]
    fn prelude_tests() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/prelude/tests");
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
        files.sort();
        let mut failures = Vec::new();
        for f in files.iter().filter(|p| p.extension().is_some_and(|x| x == "ys")) {
            let name = f.file_name().unwrap().to_string_lossy().to_string();
            let body = std::fs::read_to_string(f).unwrap();
            let prefix = format!("!ys-0\n{PRELUDE}{TEST_ASSERT}\n");
            // A blank line stands in for a stripped `!ys` header, so the
            // shifted line numbers in errors match the test file's lines.
            let rest = strip_header(&body);
            let blank = if rest.len() < body.len() { "\n" } else { "" };
            let offset = prefix.lines().count() as i64 + 1;
            let src = format!("{prefix}{blank}{rest}\n");
            match crate::ys::Ys::open().unwrap().eval(&src) {
                Ok(Value::Array(a)) if a.is_empty() => {}
                Ok(Value::Array(a)) => failures.extend(a.iter().map(|m| format!("{name}: {}", m.as_str().unwrap_or("?")))),
                Ok(other) => failures.push(format!("{name}: expected check(...) to return a list, got {other}")),
                Err(e) => failures.push(format!("{name}: {}", fix_lines(&e.to_string(), offset).trim_start_matches("main.ys: "))),
            }
        }
        assert!(failures.is_empty(), "prelude test failures:\n{}", failures.join("\n"));
    }

    /// Logs how long pathfinding takes in YAMLScript on a 64x64 maze (about
    /// 3000 open cells, the path winding through most of them): one A* path
    /// corner to corner, with diagonals, a smoothed path, and flow fields.
    /// The numbers go in docs/prelude/tilemap.md; the bounds only catch a
    /// search gone badly wrong. Run with
    /// `cargo test --release path_timing -- --ignored --nocapture`
    /// (about a minute, so it is not part of the default run).
    #[test]
    #[ignore = "slow timing log; run with --ignored --nocapture"]
    fn path_timing() {
        const N: u32 = 5;
        let grid = r##"
defn bx-cell(x y):
  if ((x % 4) == 2) && (y != ((x * 5) % 64)):
    then: "#"
    else: "."
defn bx-row(y): vec(map(\(bx-cell(_ y)) range(64)))
bx-g =: vec(map(bx-row range(64)))
bx-walk =: \(_ != "#")
"##;
        // Each eval compiles the prelude again, so time N runs of the call
        // against a run without it and take the difference.
        let run = |body: &str| {
            let src = format!("!ys-0\n{PRELUDE}{grid}{body}\n");
            let t = std::time::Instant::now();
            let v = crate::ys::Ys::open().unwrap().eval(&src).unwrap_or_else(|e| panic!("{body}: {e}"));
            (t.elapsed(), v)
        };
        let base = (0..2).map(|_| run("=>: count(bx-g)").0).min().unwrap();
        let cases = [
            ("path 64x64", "tilemap-path(bx-g [0 0] [63 63] bx-walk)", 479),
            ("path 64x64 diagonal", r#"tilemap-path(bx-g [0 0] [63 63] bx-walk {"diagonal" true})"#, 448),
            ("path 64x64 with costs", r#"tilemap-path(bx-g [0 0] [63 63] bx-walk {"cost" {"." 1}})"#, 479),
            ("short path", "tilemap-path(bx-g [0 0] [1 5] bx-walk)", 7),
            ("smoothed points", r#"tilemap-path-points(bx-g [5 5] [2021 2021] 32 bx-walk {"smooth" true})"#, 34),
            ("flow field 64x64", "get(tilemap-flow(bx-g [63 63] bx-walk) \"dist\")", 64),
            ("flow field diagonal", r#"get(tilemap-flow(bx-g [63 63] bx-walk {"diagonal" true}) "dist")"#, 64),
        ];
        for (name, call, want) in cases {
            let (t, v) = run(&format!("=>: count(last(map((fn [i] {call}) range({N}))))"));
            assert_eq!(v, json!(want), "{name}");
            let each = t.saturating_sub(base) / N;
            eprintln!("path timing: {name}: {} ms", each.as_millis());
            assert!(each < Duration::from_secs(3), "{name} took {each:?}");
        }
    }

    /// Save effects update the slots, and init sees slots and data files.
    #[test]
    fn saves_and_data_reach_init() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/savegame");
        let saves = Saves::memory(json!({"main": {"n": 2}}).as_object().unwrap().clone());
        let mut game = Game::open(&dir, 1, saves).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["n"], 2);
        assert_eq!(game.state()["items"]["sword"]["dmg"], 3);
        let fx = game.update(&json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {}, "released": {}}));
        assert!(game.error.is_none(), "{:?}", game.error);
        assert!(fx.is_empty(), "save effects are handled by Game: {fx:?}");
        assert_eq!(game.saves.slots["main"], json!({"n": 3}));
        game.start();
        assert_eq!(game.state()["n"], 3);
    }

    /// A `load` effect is answered in the next input from the slots in
    /// memory (including what an earlier update saved); online it is dropped.
    #[test]
    fn load_effect_is_answered_in_the_next_input() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/loadgame");
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        let input = || json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
        assert!(!game.has_load_requests());
        let fx = game.update(&input());
        assert!(game.error.is_none(), "{:?}", game.error);
        assert!(game.has_load_requests(), "fx {fx:?} state {}", game.state());
        let mut i = input();
        game.answer_load(&mut i);
        assert_eq!(i["load"], json!({"world": {"v": 7}, "empty": null}));
        assert!(!game.has_load_requests());
        game.update(&i);
        assert_eq!(game.state()["got"], json!({"world": {"v": 7}, "empty": null}));
        // A replayed input keeps its recorded answer.
        game.start();
        game.update(&input());
        let mut i = input();
        i["load"] = json!({"world": "recorded"});
        game.answer_load(&mut i);
        assert_eq!(i["load"], json!({"world": "recorded"}));
        // Online games drop load requests.
        game.net = json!({"me": 0, "players": 2});
        game.start();
        game.update(&input());
        assert!(!game.has_load_requests());
    }

    #[test]
    fn the_precompiled_prelude_is_this_prelude_compiled() {
        // The sources the load (load_source_inner) and the lint's prelude.ys
        // (gay-ys-host code.rs analyze_file) compile, as build/precompile.rs wrote them.
        use gay_ys_host::gay_ys_front::precompiled::matches;
        assert!(matches(PRELUDE_LOAD_PRE, &format!("!ys-0\n{PRELUDE}=>: nil\n")));
        assert!(matches(PRELUDE_LINT_PRE, &format!("!ys-0\n{PRELUDE}")));
    }

    /// A hot reload takes new config values, except start-only keys
    /// (config_keys.rs), which keep the ones the game started with.
    #[test]
    fn start_only_config_keys_outlast_a_hot_reload() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-cfg-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = |title: &str, relay: &str| {
            format!(
                "!ys-0\ndefn config()::\n  title: {title}\n  relay: {relay}\n  tick_rate: 5\n\
                 defn init(env): 0\ndefn update(s in): s\ndefn view(s): vector()\n"
            )
        };
        std::fs::write(dir.join("main.ys"), src("One", "wss://a")).unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.config.relay.as_deref(), Some("wss://a"));
        assert!(game.config_warned.iter().any(|w| w.contains("did you mean \"tick-rate\"")), "{:?}", game.config_warned);
        std::fs::write(dir.join("main.ys"), src("Two", "wss://b")).unwrap();
        game.stamp.clear();
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.config.title, "Two", "a live key changes");
        assert_eq!(game.config.relay.as_deref(), Some("wss://a"), "relay is start-only");
        assert_eq!(game.raw_config["relay"], "wss://a");
        assert!(game.config_warned.contains("relay changed: it takes effect when the game restarts"), "{:?}", game.config_warned);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Config `requires:`: a game whose capabilities this engine has starts;
    /// an unknown one stops it before init, and a fix on hot reload starts it.
    #[test]
    fn config_requires() {
        let dir = std::env::temp_dir().join(format!("gay-requires-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = |req: &str| format!("!ys-0\ndefn config():: {{requires: {req}}}\ndefn init(env):: {{n: 1}}\ndefn update(s in): s\ndefn view(s): vector()\n");
        std::fs::write(dir.join("main.ys"), src("[physics, net, 3d]")).unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["n"], 1);
        std::fs::write(dir.join("main.ys"), src("[physics, teleport]")).unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        let e = game.error.clone().unwrap_or_default();
        assert!(e.contains("unknown capability or plugin \"teleport\"") && e.contains("newer GAY Engine"), "{e}");
        assert!(!game.has_state, "init never ran");
        std::fs::write(dir.join("main.ys"), src("[physics]")).unwrap();
        game.stamp.clear();
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["n"], 1);
        // A built-in plugin loads with requires:, and the game's own
        // plugins/<name>/ stands in for the built-in of that name.
        std::fs::write(dir.join("main.ys"), src("[hex]")).unwrap();
        let game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.packages, ["hex"]);
        std::fs::create_dir_all(dir.join("plugins/hex")).unwrap();
        std::fs::write(dir.join("plugins/hex/05-hex.ys"), "!ys-0\ndefn my-hex(): 1\n").unwrap();
        let game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert!(game.packages.is_empty(), "{:?}", game.packages);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A native plugin (#101): `requires: [spatial]`, and its functions in
    /// update.
    #[test]
    fn native_plugin_requires_and_runs() {
        let dir = std::env::temp_dir().join(format!("gay-native-plugin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefn config():: {requires: [spatial]}\ndefn init(env):: {ents: [[0, 0], [5, 5], [90, 90]]}\n\
             defn update(s in): assoc(s :pairs grid-pairs(spatial-grid(s.ents 16) 10))\ndefn view(s): vector()\n",
        )
        .unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["pairs"], json!([[0, 1]]));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `input.music` reaches the game from a live `Input` (ysc's fast path)
    /// and from recorded JSON, and a recording replays the same values.
    #[test]
    fn input_music_advances_and_replays() {
        let dir = std::env::temp_dir().join(format!("gay-input-music-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = "!ys-0\n\
             defn config()::\n  tick-rate: 10\n\
             defn init(env): hash-map(\"m\" nil)\n\
             defn update(s in): assoc(s \"m\" get(in \"music\"))\n\
             defn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let open = || Game::open(&dir, 1, Saves::default()).unwrap();
        let (mut live, mut replay) = (open(), open());
        assert!(live.error.is_none(), "{:?}", live.error);
        let mut audio = crate::audio::Audio::silent();
        let mut input = Input::default();
        let mut recorded = Vec::new();
        let mut seen = Vec::new();
        for tick in 0..6u64 {
            if tick == 1 {
                audio.music(&json!({"music": "waltz"}));
            }
            if tick == 4 {
                audio.music(&json!({"music": "boss"}));
            }
            input.music = audio.music_state(0.5);
            recorded.push(input.to_json(0.5, live.tick));
            live.update_input(&input, 0.5);
            seen.push(live.state()["m"].clone());
        }
        // No audio device: the position is the update time since the music was set.
        assert_eq!(seen[0], Value::Null, "no music, no field");
        assert_eq!(seen[1]["name"], "waltz");
        assert_eq!(seen[1]["pos"], 0.5);
        assert_eq!(seen[2]["pos"], 1.0);
        assert_eq!(seen[3]["pos"], 1.5);
        assert_eq!((seen[4]["name"].clone(), seen[4]["pos"].clone()), (json!("boss"), json!(0.5)), "a new track starts over");
        assert_eq!(seen[5]["playing"], true);
        // The recording is what the game saw; replaying it, with no audio at all, gives the same values.
        for (i, inp) in recorded.iter().enumerate() {
            replay.update(inp);
            assert_eq!(replay.state()["m"], seen[i], "update {i}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// lang/*.yaml reach `tr` through engine-lang: config's default-locale
    /// first, a `locale` effect switches it (and outlasts a hot reload), a
    /// changed file applies at once, and null goes back.
    #[test]
    fn lang_tables_and_locale_effect() {
        let dir = std::env::temp_dir().join(format!("gay-lang-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("lang")).unwrap();
        std::fs::write(dir.join("lang/en.yaml"), "hi: Hello\nbye: Bye\n").unwrap();
        std::fs::write(dir.join("lang/fr.yaml"), "hi: Bonjour\n").unwrap();
        let src = "!ys-0\n\
             defn config()::\n  default-locale: en\n\
             defn init(env): hash-map(\"t\" tr(\"hi\") \"l\" locale())\n\
             defn update(s in):\n  s2 =: assoc(s \"t\" str(tr(\"hi\") \"/\" tr(\"bye\")) \"l\" locale())\n  if contains?(in \"to\"): fx(s2 set-locale(get(in \"to\"))) s2\n\
             defn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["t"], "Hello");
        let fx = game.update(&json!({"dt": 0.0, "to": "fr-CA"}));
        assert!(fx.is_empty(), "the locale effect is the engine's: {fx:?}");
        assert_eq!(game.state()["t"], "Hello/Bye", "the switch comes after this update");
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["t"], "Bonjour/Bye", "fr, with en for what fr lacks");
        assert_eq!(game.state()["l"], "fr");
        // A changed file applies without a restart.
        std::fs::write(dir.join("lang/fr.yaml"), "hi: Salut\nbye: Au revoir\n").unwrap();
        game.scenes_stamp.clear();
        assert!(game.poll_scenes());
        assert!(!game.has_scene_edit(), "strings are not a scene edit");
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["t"], "Salut/Au revoir");
        // A hot reload of the source keeps the chosen language.
        game.stamp.clear();
        assert!(game.poll_reload());
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["t"], "Salut/Au revoir");
        // null goes back to the default (no system languages in tests).
        game.update(&json!({"dt": 0.0, "to": null}));
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["t"], "Hello/Bye");
        assert_eq!(game.state()["l"], "en");
        // A table that isn't a map is an error that names the file.
        std::fs::write(dir.join("lang/fr.yaml"), "- a\n").unwrap();
        game.scenes_stamp.clear();
        game.poll_scenes();
        assert!(game.error.as_deref().is_some_and(|e| e.contains("lang/fr")), "{:?}", game.error);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn system_locales_from_posix_names() {
        assert_eq!(posix_to_bcp47("zh_TW.UTF-8").as_deref(), Some("zh-TW"));
        assert_eq!(posix_to_bcp47("en_US@euro").as_deref(), Some("en-US"));
        assert_eq!(posix_to_bcp47("de").as_deref(), Some("de"));
        assert_eq!(posix_to_bcp47("C.UTF-8"), None);
        assert_eq!(posix_to_bcp47("POSIX"), None);
        assert_eq!(posix_to_bcp47(""), None);
    }

    /// A `tick-rate` effect changes the rate until the next init, through a
    /// hot reload; config `wake` turns on mouse-move updates.
    #[test]
    fn tick_rate_effect_and_wake() {
        let dir = std::env::temp_dir().join(format!("gay-tick-rate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = "!ys-0\n\
             defn config()::\n  tick-rate: 0\n  wake: [mouse-move]\n\
             defn init(env): hash-map()\n\
             defn update(s in): fx(s hash-map(\"tick-rate\" get(in \"want\")))\n\
             defn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.config.tick_rate, 0);
        assert!(game.config.wake_mouse);
        let fx = game.update(&json!({"dt": 0.0, "want": 30}));
        assert!(fx.is_empty(), "{fx:?}");
        assert_eq!(game.config.tick_rate, 30);
        // A bad rate is reported and changes nothing.
        game.update(&json!({"dt": 0.0, "want": -1}));
        assert_eq!(game.config.tick_rate, 30);
        game.stamp.clear();
        assert!(game.poll_reload());
        assert_eq!(game.config.tick_rate, 30, "a hot reload keeps the rate");
        game.update(&json!({"dt": 0.0, "want": 0}));
        assert_eq!(game.config.tick_rate, 0);
        game.update(&json!({"dt": 0.0, "want": 60}));
        game.start();
        assert_eq!(game.config.tick_rate, 0, "init goes back to config's rate");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Pick effects stay with the game until the next input answers them,
    /// and the answer reaches update as input.picks.
    #[test]
    fn picks_wait_for_the_next_input() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("games/picking");
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        let mut input = json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {}, "released": {}, "mouse": {"x": 95, "y": 170}});
        let fx = game.update(&input);
        assert!(game.error.is_none(), "{:?}", game.error);
        assert!(fx.iter().all(|e| !crate::draw::is_pick(e)), "{fx:?}");
        assert_eq!(game.picks, vec![json!({"pick": [95, 170], "tag": "hover"})]);
        input["picks"] = crate::draw::pick_view(&mut crate::draw::NoTextures, game.view.nodes(), 1.0, (640, 360), &game.picks);
        assert_eq!(input["picks"], json!({"hover": ["ball", "panel"]}));
        game.update(&input);
        assert_eq!(game.state()["hover"], "ball");
        game.start();
        assert!(game.picks.is_empty());
    }

    /// A pick effect returned from init is answered in the first update's
    /// input, like one from update (#670).
    #[test]
    fn picks_from_init_wait_for_the_first_input() {
        let dir = std::env::temp_dir().join(format!("gay-init-picks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefn init(env):\n  fx: hash-map(\"got\" nil) hash-map(\"pick\" vector(10 10) \"tag\" \"r\")\n\
             defn update(s in):\n  r =: get-in(in [\"picks\" \"r\"])\n  =>: if(r assoc(s \"got\" r) s)\n\
             defn view(_):\n  =>: vector(hash-map(\"rect\" vector(0 0 40 40) \"id\" \"box\"))\n",
        )
        .unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.picks, vec![json!({"pick": [10, 10], "tag": "r"})]);
        let mut input = json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
        input["picks"] = crate::draw::pick_view(&mut crate::draw::NoTextures, game.view.nodes(), 1.0, (640, 360), &game.picks);
        assert_eq!(input["picks"], json!({"r": ["box"]}));
        let fx = game.update(&input);
        assert!(game.error.is_none(), "{:?}", game.error);
        assert!(fx.iter().all(|e| !crate::draw::is_pick(e)), "{fx:?}");
        assert_eq!(game.state()["got"], json!(["box"]));
        assert!(game.picks.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// fs requests (from init too) wait for the next input, which answers
    /// them in input.fs; a recorded answer is kept and the files are not
    /// touched again; read-only folders refuse writes.
    #[test]
    fn fs_requests_are_answered_in_the_next_input() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/files");
        let root = std::env::temp_dir().join(format!("gay-engine-fs-game-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("scenes")).unwrap();
        std::fs::write(root.join("notes.txt"), "x").unwrap();
        let mut game = Game::open_edit(&src, &root, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["edit"], json!({"dir": root.to_string_lossy()}));
        assert!(game.has_fs_requests(), "init's fs-list waits");
        let input = |pressed: &str| json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {pressed: true}, "released": {}});
        let mut i = input("w");
        game.answer_fs(&mut i);
        assert_eq!(i["fs"]["ls"]["entries"].as_array().unwrap().len(), 2);
        game.update(&i);
        assert_eq!(game.state()["listed"], json!(["notes.txt", "scenes"]));
        assert!(game.has_fs_requests(), "the write waits for the next input");
        let mut i = input("r");
        game.answer_fs(&mut i);
        assert_eq!(i["fs"], json!({"w": {"ok": true}}));
        assert_eq!(std::fs::read_to_string(root.join("scenes/new.yaml")).unwrap(), "id: a\npos: [1, 2]\n");
        game.update(&i);
        assert_eq!(game.state()["wrote"], true);
        // A replayed input keeps its recorded answer.
        let mut i = input("");
        i["fs"] = json!({"r": {"data": "recorded"}});
        game.answer_fs(&mut i);
        assert_eq!(i["fs"], json!({"r": {"data": "recorded"}}));
        game.update(&i);
        assert_eq!(game.state()["read"], "recorded");
        // Read-only (replay, shot): writes fail and nothing is written.
        std::fs::remove_file(root.join("scenes/new.yaml")).unwrap();
        game.files.access = crate::files::Access::Read;
        game.update(&input("w"));
        let mut i = input("");
        game.answer_fs(&mut i);
        assert!(i["fs"]["w"]["error"].is_string(), "{i}");
        assert!(!root.join("scenes/new.yaml").exists());
        // Online games drop fs requests.
        game.net = json!({"me": 0, "players": 2});
        game.update(&input("w"));
        assert!(!game.has_fs_requests());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Floats come back from YS with every bit. serde_json's default float
    /// reader is off by one bit for about one float in ten, which made the
    /// desktop and the browser (whose JSON.parse is exact) disagree; the
    /// float_roundtrip feature fixes it.
    #[test]
    fn floats_cross_the_boundary_exactly() {
        let v: Value = serde_json::from_str("[0.050000000000000044]").unwrap();
        assert_eq!(v[0].as_f64().unwrap().to_bits(), 0.050000000000000044f64.to_bits());
        let ys = crate::ys::Ys::open().unwrap();
        // 0.3 minus 1/60 fifteen times, as a game counting down a timer would.
        let got = ys.eval("!ys-0\n=>: reduce(\\(_1 - _2) 0.3 repeat(15 (1 / 60)))\n").unwrap();
        let mut want = 0.3f64;
        for _ in 0..15 {
            want -= 1.0 / 60.0;
        }
        assert_eq!(got.as_f64().unwrap().to_bits(), want.to_bits(), "got {got}, want {want}");
    }

    /// The desync check's hash: the same for equal states however they were
    /// built, different for a last-bit float change or 2 vs 2.0, and the
    /// hashed state is kept for a while.
    #[test]
    fn state_hashes_for_the_desync_check() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/savegame");
        let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
        let mut hash = |state: Value, tick: u64| {
            game.set_state(&state).unwrap();
            game.state_hash(tick, None).unwrap()
        };
        let a = hash(json!({"seed": 1, "n": 2, "x": 0.1, "v": [1, 2]}), 60);
        let b = hash(json!({"v": [1, 2], "x": 0.1, "n": 2, "seed": 1}), 120);
        let c = hash(json!({"seed": 1, "n": 2, "x": 0.10000000000000002, "v": [1, 2]}), 180);
        let d = hash(json!({"seed": 1, "n": 2.0, "x": 0.1, "v": [1, 2]}), 240);
        assert_eq!(a, b, "key order does not matter");
        assert_ne!(a, c, "the last bit of a float does");
        assert_ne!(a, d, "and so does 2 vs 2.0");
        // The same on the desktop and in the browser.
        assert_eq!(a, 626086485);
        assert_eq!(game.hashed_state(120)["v"], json!([1, 2]));
        game.state_hash(300, Some(60)).unwrap();
        assert!(game.hashed_state(60).is_null());
    }

    /// The state stays in YS between ticks: state() fetches it once per
    /// tick, set_state() replaces it, and a failing update keeps the old one.
    #[test]
    fn state_stays_in_ys() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/savegame");
        let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
        let input = json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
        assert_eq!(game.state()["n"], 0);
        game.update(&input);
        game.update(&input);
        assert_eq!(game.state()["n"], 2);
        game.set_state(&json!({"seed": 1, "n": 40})).unwrap();
        game.update(&input);
        assert_eq!(game.state()["n"], 41);
        game.set_state(&json!({"seed": 1, "n": null})).unwrap();
        game.update(&input);
        assert!(game.error.is_some());
        assert_eq!(game.state()["n"], Value::Null);
    }

    #[test]
    fn history_config_key_and_line() {
        assert_eq!(Config::from_json(&json!({})).history, None);
        assert_eq!(Config::from_json(&json!({"history": 0})).history, Some(0));
        assert_eq!(Config::from_json(&json!({"history": 120})).history, Some(120));
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/savegame");
        let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
        assert_eq!(game.history_line(), "history: off");
        game.history = 3;
        assert!(game.history_line().starts_with("history: "));
        assert!(game.history_line().contains("0 states kept"));
    }

    /// Time travel keeps states inside YS: update() keeps each new state,
    /// restore() goes back to one, and forget_after() drops the later ones.
    #[test]
    fn kept_states_for_time_travel() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/savegame");
        let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
        game.history = 3;
        let input = json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
        let first = game.keep().unwrap();
        let mut ids = vec![first];
        for _ in 0..4 {
            game.update(&input);
            ids.push(game.last_kept.unwrap());
        }
        assert_eq!(game.state()["n"], 4);
        // Only the last 3 are kept.
        assert_eq!(game.kept, VecDeque::from(ids[2..].to_vec()));
        game.restore(ids[2], 2);
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["n"], 2);
        game.forget_after(ids[2]);
        assert_eq!(game.kept, VecDeque::from(vec![ids[2]]));
        game.update(&input);
        assert_eq!(game.state()["n"], 3);
        game.restore(ids[3], 3); // forgotten
        assert!(game.error.as_deref().unwrap_or("").contains("no longer kept"), "{:?}", game.error);
        // Forgetting returns nil, not the kept map (it would be converted to
        // JSON on every update once the history is full).
        let kept = game.kept.front().copied().unwrap();
        let r = game.eval(&format!("!ys-0\n=>: engine-forget([{}])\n", kept + 1000)).unwrap();
        assert_eq!(r, Value::Null);
    }

    #[test]
    fn kept_history_memory_at_5000_entities() {
        let dir = std::env::temp_dir().join(format!("gay_5k_history_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("main.ys"),
            r#"!ys-0
defn init(env):
  ents =: vec(map(\(hash-map("id" _ "x" _ "y" (_ * 2))) range(5000)))
  =>: hash-map("ents" ents "n" 0)
defn update(s in):
  n =: inc(s.n)
  ents =: reduce(\(update-in _1 [_2 "x"] inc) s.ents range(25))
  =>: hash-map("ents" ents "n" n)
defn view(s): vector()
"#,
        )
        .unwrap();
        let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.history = 600;
        game.history_bytes = 1 << 40; // measure, but never trim yet
        game.keep().unwrap();
        let one_bytes = game.kept_bytes();
        assert!(one_bytes > 5000 * 64, "one state at 5000 entities: {one_bytes} B");
        let input = json!({"dt": 0.016, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
        let started = std::time::Instant::now();
        for _ in 0..60 {
            game.update(&input);
            assert!(game.error.is_none(), "{:?}", game.error);
        }
        let per_tick = started.elapsed() / 60;
        let sixty_bytes = game.kept_bytes();
        let started = std::time::Instant::now();
        let walked = game.kept_bytes_walk();
        let walk_time = started.elapsed();
        eprintln!(
            "5000 entities: one state {one_bytes} B, 61 states {sixty_bytes} B, {per_tick:?}/tick with growth measured; \
             full walk {walked} B in {walk_time:?}"
        );
        // Structural sharing: each tick changes 25 entities, so 61 kept
        // states cost far less than 61 whole ones.
        assert!(
            sixty_bytes < one_bytes * 15,
            "expected structural sharing at 5000 entities: one={one_bytes} B, 61={sixty_bytes} B"
        );
        assert!(sixty_bytes > one_bytes, "growth counted: one={one_bytes} B, 61={sixty_bytes} B");
        // The full walk counts each state's copy of the entity vector, so
        // it can only be bigger than the estimate.
        assert!(sixty_bytes <= walked, "estimate {sixty_bytes} B over the full walk {walked} B");
        // Capping by history_bytes drops older kept states while keeping at least 1.
        game.history_bytes = one_bytes + (sixty_bytes - one_bytes) / 2;
        game.trim_history_to_bytes();
        assert!(game.kept.len() < 61, "expected trim, kept={}", game.kept.len());
        assert!(!game.kept.is_empty());
        assert!(game.kept_bytes() <= game.history_bytes);
        // Trimming keeps the history in step with what YS still holds.
        let oldest = game.oldest_kept().unwrap();
        game.restore(oldest, 0);
        assert!(game.error.is_none(), "{:?}", game.error);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kept_history_counts_a_shared_vector_once() {
        let dir = std::env::temp_dir().join(format!("gay_shared_vec_history_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A big level vector that never changes, and a counter that does.
        std::fs::write(
            dir.join("main.ys"),
            r#"!ys-0
defn init(env):
  =>: hash-map("level" vec(range(20000)) "n" 0)
defn update(s in): assoc(s "n" inc(s.n))
defn view(s): vector()
"#,
        )
        .unwrap();
        let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.history = 600;
        game.history_bytes = 64 << 20;
        game.keep().unwrap();
        let one_bytes = game.kept_bytes();
        let input = json!({"dt": 0.016, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
        for _ in 0..599 {
            game.update(&input);
        }
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.kept.len(), 600);
        // 600 states share the one level vector: about one state's worth,
        // not 600 (the old full walk counted it per state).
        let bytes = game.kept_bytes();
        assert!(bytes < one_bytes * 2, "one={one_bytes} B, 600 states={bytes} B");
        // A cap below that trims down to the newest state only.
        game.history_bytes = one_bytes / 2;
        game.trim_history_to_bytes();
        assert_eq!(game.kept.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn memory_profiler_finds_the_growing_part() {
        let dir = std::env::temp_dir().join(format!("gay_memprof_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A trail that gains a point every tick, next to a small score.
        std::fs::write(
            dir.join("main.ys"),
            r#"!ys-0
defn config():: {tick-rate: 60}
defn init(env): hash-map("trail" vector() "score" 0)
defn update(s in): assoc(s "trail" conj(s.trail hash-map("x" s.score "y" 1)) "score" inc(s.score))
defn view(s): vector()
"#,
        )
        .unwrap();
        let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.profile(true);
        let input = json!({"dt": 0.016, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
        for _ in 0..720 {
            game.update(&input);
        }
        assert!(game.error.is_none(), "{:?}", game.error);
        // One sample a game second.
        assert_eq!(game.mem.samples.len(), 12);
        let m = crate::memprof::section(&mut game);
        assert_eq!(m["runtime"], "ysc");
        assert_eq!(m["tick"], 720);
        assert!(m["state-bytes"].as_u64().unwrap() > 720 * 100, "{m}");
        assert_eq!(m["state-values"]["maps"], 721);
        assert_eq!(m["largest"][0]["path"], json!(["trail"]));
        assert_eq!(m["largest"][0]["items"], 720);
        assert_eq!(m["largest"][0]["kind"], "vector");
        assert!(m["largest"].as_array().unwrap().iter().any(|p| p["at"] == "trail[0]" && p["of"] == 720), "{m}");
        assert_eq!(m["growth"]["growing"], true, "{m}");
        assert!(m["growth"]["warning"].as_str().unwrap().contains("still growing"));
        let text = crate::memprof::text(&m);
        assert!(text.contains("memory warning:"), "{text}");
        assert!(text.contains("trail[0]  (biggest of 720)"), "{text}");
        // Off: no more samples, and the ones taken stay for the report.
        game.profile(false);
        for _ in 0..120 {
            game.update(&input);
        }
        assert_eq!(game.mem.samples.len(), 12);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Replays the Delve demo.
    #[test]
    fn delve_demo_replays_deterministically() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("games/delve");
        let rec = std::fs::read_to_string(dir.join("demo.jsonl")).unwrap();
        let mut lines = rec.lines();
        let head: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
        let mut game = Game::open(&dir, head["seed"].as_u64().unwrap(), Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        for l in lines {
            game.update(&serde_json::from_str(l).unwrap());
        }
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["mode"], "dead");
        assert_eq!(game.state()["level"], 2);
        assert_eq!(game.state()["gold"], 53);
        assert_eq!(game.state()["kills"], 8);
    }

    /// Physics (games/tumble): the same recording gives the same world
    /// twice, and time travel restores the world along with the state.
    #[test]
    fn tumble_physics_replays_and_restores() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("games/tumble");
        let rec = std::fs::read_to_string(dir.join("demo.jsonl")).unwrap();
        let mut lines = rec.lines();
        let head: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
        let inputs: Vec<Value> = lines.map(|l| serde_json::from_str(l).unwrap()).collect();
        let seed = head["seed"].as_u64().unwrap();
        let mut game = Game::open(&dir, seed, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.history = 120;
        game.keep();
        let mut mid = None;
        for (i, inp) in inputs.iter().enumerate() {
            game.update(inp);
            if i == inputs.len() - 70 {
                mid = Some((game.last_kept.unwrap(), game.tick, i + 1));
            }
        }
        assert!(game.error.is_none(), "{:?}", game.error);
        let end = game.state().clone();
        assert_eq!(end["next"], 5, "four drops");
        let hero = &end["physics"]["bodies"]["hero"];
        assert!(hero["x"].as_f64().unwrap() > 300.0, "the hero crossed the bridge: {hero}");

        // A second run from scratch ends in exactly the same state.
        let mut again = Game::open(&dir, seed, Saves::default()).unwrap();
        for inp in &inputs {
            again.update(inp);
        }
        assert_eq!(*again.state(), end);

        // Back 70 ticks (past a full snapshot), then the same inputs again.
        let (kept, tick, next) = mid.unwrap();
        game.restore(kept, tick);
        game.forget_after(kept);
        for inp in &inputs[next..] {
            game.update(inp);
        }
        assert_eq!(*game.state(), end);
    }

    /// Time travel: restoring an earlier state and feeding the same inputs
    /// again ends in the same state.
    #[test]
    fn restore_then_replay_matches() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("games/delve");
        let rec = std::fs::read_to_string(dir.join("demo.jsonl")).unwrap();
        let mut lines = rec.lines();
        let head: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
        let inputs: Vec<Value> = lines.map(|l| serde_json::from_str(l).unwrap()).collect();
        let mut game = Game::open(&dir, head["seed"].as_u64().unwrap(), Saves::default()).unwrap();
        let mid = inputs.len() / 2;
        game.history = inputs.len() + 1;
        let mut saved = None;
        for (i, inp) in inputs.iter().enumerate() {
            if i == mid {
                saved = Some((game.keep().unwrap(), game.tick, game.view.clone()));
            }
            game.update(inp);
        }
        let end = game.state().clone();
        let (kept, tick, view) = saved.unwrap();
        game.restore(kept, tick);
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.tick, tick);
        assert_eq!(game.view, view, "restore renders the restored state");
        for inp in &inputs[mid..] {
            game.update(inp);
        }
        assert_eq!(*game.state(), end);
    }

    /// Rollback frames (plan R1) keep the engine's side of a tick too: a
    /// `tick-rate` change and a `locale` choice made after a frame are undone
    /// by loading it; `advance` leaves the view alone and holds saves back;
    /// a dropped frame can't be loaded; a restart forgets every frame.
    #[test]
    fn rollback_frames_keep_the_engine_side() {
        let dir = std::env::temp_dir().join(format!("gay-rollback-frames-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("lang")).unwrap();
        std::fs::write(dir.join("lang/en.yaml"), "hi: Hello\n").unwrap();
        std::fs::write(dir.join("lang/fr.yaml"), "hi: Bonjour\n").unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\n\
             defn config():: {default-locale: en}\n\
             defn init(env):: {n: 0}\n\
             defn update(s in):\n  s2 =: assoc(s \"n\" inc(s.n))\n  \
               cond:\n    (s2.n == 2): fx(s2 hash-map(\"tick-rate\" 30) hash-map(\"locale\" \"fr\") hash-map(\"save\" s2 \"slot\" \"slot\") hash-map(\"sound\" \"hit\"))\n    else: s2\n\
             defn view(s): vector(hash-map(\"text\" str(s.n \" \" tr(\"hi\"))))\n",
        )
        .unwrap();
        let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        let input = |t: u64| json!({"dt": 1.0 / 60.0, "tick": t});
        game.update(&input(0));
        let view1 = game.view.clone();
        game.snap(1).unwrap();
        let fx = game.advance(&input(1));
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.tick, 2);
        assert_eq!(game.config.tick_rate, 30, "tick-rate applies in advance");
        assert_eq!(game.eval("!ys-0\n=>: tr(\"hi\")\n").unwrap(), json!("Bonjour"), "and so does locale");
        assert_eq!(game.view, view1, "advance does not render");
        assert!(fx.iter().any(|e| e.get("save").is_some()), "saves come back for later: {fx:?}");
        assert!(fx.iter().any(|e| e.get("sound").is_some()), "{fx:?}");
        assert!(!fx.iter().any(|e| e.get("tick-rate").is_some() || e.get("locale").is_some()), "{fx:?}");
        assert!(game.saves.slots.get("slot").is_none(), "advance does not save");
        let fx = game.commit_saves(fx);
        assert!(game.saves.slots.get("slot").is_some());
        assert!(!fx.iter().any(|e| e.get("save").is_some()));
        game.render();
        assert_ne!(game.view, view1);

        game.load(1).unwrap();
        assert_eq!(game.tick, 1);
        assert_eq!(game.state()["n"], 1);
        assert_eq!(game.config.tick_rate, 60, "the frame's tick rate");
        assert_eq!(game.eval("!ys-0\n=>: tr(\"hi\")\n").unwrap(), json!("Hello"), "and its locale");
        game.render();
        assert_eq!(game.view, view1);

        game.drop_frames(&[1]);
        assert!(game.load(1).is_err());
        game.snap(5).unwrap();
        game.start();
        assert!(game.load(5).is_err(), "a restart forgets the frames");
        assert_eq!(game.eval("!ys-0\n=>: count(deref(engine-frames))\n").unwrap(), json!(0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Time travel against a straight run: for any run of key and mouse
    /// input on a grid game (delve) and a physics game (tumble), going back
    /// to any kept tick gives exactly the state that tick had, and playing
    /// the same input on from there ends in the same state and the same
    /// desync hash; and so again after going back a second time.
    mod snapshot_props {
        use super::*;
        use proptest::prelude::*;

        const KEYS: [&str; 6] = ["left", "right", "up", "down", "space", "z"];

        /// One tick's input per entry: keys held (bit set), mouse x, y, down.
        fn ticks() -> impl Strategy<Value = Vec<(u8, u16, u16, bool)>> {
            prop::collection::vec((0u8..64, 0u16..640, 0u16..480, any::<bool>()), 4..40)
        }

        /// The inputs as the engine's input maps, pressed and released from
        /// one tick to the next.
        fn inputs(t: &[(u8, u16, u16, bool)], dt: f64) -> Vec<Value> {
            let mut prev = (0u8, false);
            t.iter()
                .enumerate()
                .map(|(i, &(k, x, y, down))| {
                    let set = |bits: u8| -> Value {
                        Value::Object(KEYS.iter().enumerate().filter(|(j, _)| bits & (1 << j) != 0).map(|(_, n)| (n.to_string(), json!(true))).collect())
                    };
                    let v = json!({"dt": dt, "tick": i, "keys": set(k), "pressed": set(k & !prev.0), "released": set(prev.0 & !k),
                        "mouse": {"x": x, "y": y, "down": down, "pressed": down && !prev.1, "released": !down && prev.1, "wheel": 0, "wheel-x": 0}});
                    prev = (k, down);
                    v
                })
                .collect()
        }

        /// Mirrors the debugger (devtools.rs): the state after init is kept
        /// with keep(), each update keeps its own (so physics is kept as
        /// steps from a full copy every 30 ids), and resuming from a past
        /// tick forgets the states after it before replaying.
        fn check(game_dir: &str, dt: f64, t: &[(u8, u16, u16, bool)], a: usize, b: usize) -> Result<(), TestCaseError> {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(game_dir);
            let inputs = inputs(t, dt);
            let mut game = Game::open(&dir, 7, Saves::default()).unwrap();
            prop_assert!(game.error.is_none(), "{:?}", game.error);
            game.history = 2 * inputs.len() + 4;
            // A straight run; kept[i] is the state before tick i.
            let mut kept = vec![(game.keep().unwrap(), game.tick, game.state().clone())];
            for inp in &inputs {
                game.update(inp);
                prop_assert!(game.error.is_none(), "{:?}", game.error);
                kept.push((game.last_kept.unwrap(), game.tick, game.state().clone()));
            }
            let end = game.state().clone();
            let end_hash = game.state_hash(u64::MAX - 1, None);
            prop_assert!(end_hash.is_some());
            // The second rewind goes back into history made by the first replay.
            for (n, at) in [a % inputs.len(), b % inputs.len()].into_iter().enumerate() {
                let (id, tick, state) = kept[at].clone();
                game.restore(id, tick);
                prop_assert!(game.error.is_none(), "{:?}", game.error);
                prop_assert_eq!(game.tick, tick);
                prop_assert_eq!(game.state(), &state, "the state kept before tick {}", at);
                game.forget_after(id);
                kept.truncate(at + 1);
                for inp in &inputs[at..] {
                    game.update(inp);
                    prop_assert!(game.error.is_none(), "{:?}", game.error);
                    kept.push((game.last_kept.unwrap(), game.tick, game.state().clone()));
                }
                prop_assert_eq!(game.state(), &end, "replayed from tick {}", at);
                prop_assert_eq!(game.state_hash(u64::MAX - 2 - n as u64, None), end_hash);
            }
            Ok(())
        }

        /// Rollback against a straight run (plan R1): each tick keeps a
        /// frame and advances without view; from tick `a` on the inputs are
        /// a wrong guess (nothing pressed, the mouse still), until going
        /// back to frame `a` and running the real inputs again. That must
        /// end in the straight run's state and desync hash, and the view
        /// rendered then must be the straight run's view.
        fn check_rollback(game_dir: &str, dt: f64, t: &[(u8, u16, u16, bool)], a: usize) -> Result<(), TestCaseError> {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(game_dir);
            let inputs = inputs(t, dt);
            let mut straight = Game::open(&dir, 7, Saves::default()).unwrap();
            for inp in &inputs {
                straight.update(inp);
                prop_assert!(straight.error.is_none(), "{:?}", straight.error);
            }
            let end = straight.state().clone();
            let end_hash = straight.state_hash(u64::MAX - 1, None);

            let mut game = Game::open(&dir, 7, Saves::default()).unwrap();
            let at = a % inputs.len();
            let guess = |i: usize| json!({"dt": dt, "tick": i, "keys": {}, "pressed": {}, "released": {},
                "mouse": {"x": 0, "y": 0, "down": false, "pressed": false, "released": false, "wheel": 0, "wheel-x": 0}});
            for (i, inp) in inputs.iter().enumerate() {
                game.snap(i as u64).unwrap();
                game.advance(&if i < at { inp.clone() } else { guess(i) });
                prop_assert!(game.error.is_none(), "{:?}", game.error);
            }
            game.load(at as u64).unwrap();
            prop_assert_eq!(game.tick, at as u64);
            game.drop_frames(&(at as u64 + 1..inputs.len() as u64).collect::<Vec<_>>());
            for (i, inp) in inputs.iter().enumerate().skip(at) {
                game.snap(i as u64).unwrap();
                game.advance(inp);
                prop_assert!(game.error.is_none(), "{:?}", game.error);
            }
            game.render();
            prop_assert_eq!(game.tick, straight.tick);
            prop_assert_eq!(game.state(), &end, "rolled back to tick {}", at);
            prop_assert_eq!(game.state_hash(u64::MAX - 1, None), end_hash);
            prop_assert_eq!(&game.view, &straight.view);
            Ok(())
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(24))]
            #[test]
            fn going_back_and_replaying_matches_a_straight_run_on_delve(t in ticks(), a in any::<usize>(), b in any::<usize>()) {
                check("games/delve", 0.0, &t, a, b)?;
            }

            #[test]
            fn going_back_and_replaying_matches_a_straight_run_with_physics(t in ticks(), a in any::<usize>(), b in any::<usize>()) {
                check("games/tumble", 1.0 / 60.0, &t, a, b)?;
            }

            #[test]
            fn rolling_back_a_wrong_guess_matches_a_straight_run_on_delve(t in ticks(), a in any::<usize>()) {
                check_rollback("games/delve", 0.0, &t, a)?;
            }

            #[test]
            fn rolling_back_a_wrong_guess_matches_a_straight_run_with_physics(t in ticks(), a in any::<usize>()) {
                check_rollback("games/tumble", 1.0 / 60.0, &t, a)?;
            }

            #[test]
            fn rolling_back_a_wrong_guess_matches_a_straight_run_in_3d(t in ticks(), a in any::<usize>()) {
                check_rollback("games/dominoes", 1.0 / 60.0, &t, a)?;
            }
        }
    }

    fn write_and_bump_mtime(path: &Path, content: &str, secs_ahead: u64) {
        std::fs::write(path, content).unwrap();
        let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        let _ = f.set_modified(SystemTime::now() + Duration::from_secs(secs_ahead));
    }

    #[test]
    fn ysc_incremental_reload_keeps_state_and_skips_unchanged_files() {
        let dir = std::env::temp_dir().join(format!("gay-inc-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("src/a-base.ys"),
            "!ys-0\ndefonce a-evals: atom(0)\na-bump =: swap!(a-evals inc)\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/b-more.ys"),
            "!ys-0\ndefn b-val(): 10\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefn init(env):: {n: 0, count: 0}\ndefn update(s in): merge(s {\"n\" b-val() \"count\" (s.count + 1)})\ndefn view(s): vector()\n",
        )
        .unwrap();

        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.eval("!ys-0\n=>: deref(a-evals)\n").unwrap(), json!(1));
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.tick, 1);
        assert_eq!(game.state()["n"], 10);
        assert_eq!(game.state()["count"], 1);

        // Edit only src/b-more.ys: state is kept, new b-val() runs, and src/a-base.ys is NOT re-evaluated.
        write_and_bump_mtime(
            &dir.join("src/b-more.ys"),
            "!ys-0\ndefn b-val(): 20\n",
            2,
        );
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.tick, 1);
        assert_eq!(game.state()["count"], 1);
        assert_eq!(game.eval("!ys-0\n=>: deref(a-evals)\n").unwrap(), json!(1));

        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.tick, 2);
        assert_eq!(game.state()["n"], 20);
        assert_eq!(game.state()["count"], 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An error inside a prelude function names the prelude's own line, even
    /// when the game is longer than that line (it used to be read as a line
    /// of the game, with a snippet of the game's text).
    #[test]
    fn ysc_prelude_errors_name_the_prelude() {
        let dir = std::env::temp_dir().join(format!("gay-prelude-err-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let filler: String = (0..400).map(|i| format!("# filler {i}\n")).collect();
        std::fs::write(
            dir.join("main.ys"),
            format!("!ys-0\n{filler}defn init(env):: {{x: 1}}\ndefn update(s in):\n  lerp(\"a\" 1 0.5)\ndefn view(s): vector()\n"),
        )
        .unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        let e = game.error.clone().unwrap_or_default();
        assert!(e.starts_with("update(): prelude:"), "{e}");
        assert!(!e.contains("filler"), "{e}");
        assert!(e.contains("(b - a)"), "{e}");
        assert!(e.contains("in update, calling lerp (main.ys:404:3)"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ysc_reload_keeps_state_on_removed_referenced_fn() {
        let dir = std::env::temp_dir().join(format!("gay-inc-ref-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("src/b-more.ys"),
            "!ys-0\ndefn helper(): 10\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefn init(env):: {n: 0}\ndefn update(s in): assoc(s \"n\" helper())\ndefn view(s): vector()\n",
        )
        .unwrap();

        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.tick, 1);
        assert_eq!(game.state()["n"], 10);

        // Remove helper() while main.ys still references it -> the whole game
        // compiles again and the state is kept.
        write_and_bump_mtime(
            &dir.join("src/b-more.ys"),
            "!ys-0\ndefn other(): 99\n",
            2,
        );
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.tick, 1);
        assert_eq!(game.state()["n"], 10);

        // A new file is a full reload too, and keeps the state.
        write_and_bump_mtime(&dir.join("src/c-new.ys"), "!ys-0\ndefn helper(): 30\n", 3);
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.tick, 1);
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["n"], 30);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Any state and any new init: a reload that changes init keeps every
    /// key of the state as it is and adds only the keys it lacks, with
    /// init's values (driver.ys engine-merge-init); a state that is not a
    /// map stays as it is. The game then keeps running.
    mod reload_props {
        use super::*;
        use proptest::prelude::*;

        fn leaf() -> impl Strategy<Value = Value> {
            prop_oneof![
                Just(Value::Null),
                any::<bool>().prop_map(Value::from),
                (-1000i64..1000).prop_map(Value::from),
                prop_oneof![Just(1.5), Just(-0.25), Just(1e6)].prop_map(Value::from),
                "[a-z]{0,6}".prop_map(Value::from),
            ]
        }

        fn value() -> impl Strategy<Value = Value> {
            leaf().prop_recursive(3, 16, 4, |inner| {
                prop_oneof![
                    prop::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
                    prop::collection::btree_map("[a-d]", inner, 0..4).prop_map(|m| Value::Object(m.into_iter().collect())),
                ]
            })
        }

        fn top() -> impl Strategy<Value = Value> {
            // Mostly maps, with keys from a small set so state and init share
            // some; now and then a state that is no map at all.
            prop_oneof![
                6 => prop::collection::btree_map("[a-f]", value(), 0..6).prop_map(|m| Value::Object(m.into_iter().collect())),
                1 => value(),
            ]
        }

        fn main_ys(init: &Value) -> String {
            // init returns its value as data; update keeps the state.
            // JSON is YAML flow data, which `::` reads as it is.
            format!("!ys-0\ndefn init(env):: {init}\ndefn update(s in): s\ndefn view(s): vector()\n")
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(48))]
            #[test]
            fn a_reload_merges_init_without_losing_state(state in top(), init in top()) {
                let dir = std::env::temp_dir().join(format!("gay-reload-prop-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join("main.ys"), main_ys(&state)).unwrap();
                let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
                prop_assert!(game.error.is_none(), "{:?}", game.error);
                game.update(&json!({"dt": 0.0}));
                prop_assert_eq!(game.state(), &state);

                write_and_bump_mtime(&dir.join("main.ys"), &main_ys(&init), 2);
                game.poll_reload();
                prop_assert!(game.error.is_none(), "{:?}", game.error);
                let want = match (&state, &init) {
                    (Value::Object(s), Value::Object(i)) => {
                        let mut m = s.clone();
                        for (k, v) in i {
                            m.entry(k.clone()).or_insert(v.clone());
                        }
                        Value::Object(m)
                    }
                    _ => state.clone(),
                };
                prop_assert_eq!(game.state(), &want);
                game.update(&json!({"dt": 0.0}));
                prop_assert!(game.error.is_none(), "{:?}", game.error);
                prop_assert_eq!(game.state(), &want);
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn ysc_reload_merges_new_init_keys_into_the_state() {
        let dir = std::env::temp_dir().join(format!("gay-inc-init-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefn init(env):: {x: 1}\ndefn update(s in): assoc(s \"x\" (s.x + 1))\ndefn view(s): vector()\n",
        )
        .unwrap();

        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.tick, 2);
        assert_eq!(game.state()["x"], 3);

        // Add a key `y` to init: the state is kept and gets y from init.
        write_and_bump_mtime(
            &dir.join("main.ys"),
            "!ys-0\ndefn init(env):: {x: 1, y: 2}\ndefn update(s in): assoc(s \"x\" (s.x + 1))\ndefn view(s): vector()\n",
            2,
        );
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.tick, 2);
        assert_eq!(game.state(), &json!({"x": 3, "y": 2}));

        // An init that is no literal map is merged the same way.
        write_and_bump_mtime(
            &dir.join("main.ys"),
            "!ys-0\ndefn init(env): assoc({\"x\" 1 \"y\" 2} \"z\" env.seed)\ndefn update(s in): assoc(s \"x\" (s.x + 1))\ndefn view(s): vector()\n",
            3,
        );
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.tick, 2);
        assert_eq!(game.state(), &json!({"x": 3, "y": 2, "z": 1}));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ysc_reload_keeps_state_when_init_is_removed() {
        let dir = std::env::temp_dir().join(format!("gay-inc-init-rm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefn init(env):: {x: 1}\ndefn update(s in): assoc(s \"x\" (s.x + 1))\ndefn view(s): vector()\n",
        )
        .unwrap();

        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.tick, 1);
        assert_eq!(game.state()["x"], 2);

        // Remove init from main.ys: the running game keeps its state.
        write_and_bump_mtime(
            &dir.join("main.ys"),
            "!ys-0\ndefn update(s in): assoc(s \"x\" (s.x + 1))\ndefn view(s): vector()\n",
            2,
        );
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.tick, 1);
        assert_eq!(game.state()["x"], 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ysc_reload_falls_back_to_full_restart_on_macro_change() {
        let dir = std::env::temp_dir().join(format!("gay-inc-macro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\ndefmacro bump [x]: list(symbol(\"add\") x 1)\ndefn init(env):: {x: 0}\ndefn update(s in): assoc(s \"x\" bump(s.x))\ndefn view(s): vector()\n",
        )
        .unwrap();

        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.profile(true);
        assert!(game.profile_trace(true));
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.tick, 1);
        assert_eq!(game.state()["x"], 1);
        // A breakpoint that can't stop (no code after it), to see it kept.
        game.debug(&json!({"breakpoints": [{"file": "main.ys", "line": 6}]}));

        // Change defmacro -> macro changed -> full restart (tick == 0, state reset to init).
        write_and_bump_mtime(
            &dir.join("main.ys"),
            "!ys-0\ndefmacro bump [x]: list(symbol(\"add\") x 10)\ndefn init(env):: {x: 0}\ndefn update(s in): assoc(s \"x\" bump(s.x))\ndefn view(s): vector()\n",
            2,
        );
        assert!(game.poll_reload());
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.tick, 0);
        assert_eq!(game.state()["x"], 0);
        // The debugger stays on with its breakpoints.
        let debug = game.debug_state();
        assert_eq!(debug["on"], true);
        assert_eq!(debug["breakpoints"], json!([{"file": "main.ys", "line": 6, "at": null}]));
        // --profile stays on in the new runtime and keeps the old one's calls.
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["x"], 10);
        assert!(game.profile_tracing(), "the timeline goes on too");
        let p = game.profile_take_all();
        let update = p.rows.iter().find(|r| r.name == "update").unwrap();
        assert_eq!((update.file.as_str(), update.calls), ("main.ys", 2));
        // The call tree adds up across the restart: one update node.
        let nodes: Vec<_> = p.stacks.iter().filter(|n| n.name == "update").collect();
        assert_eq!(nodes.len(), 1, "{:?}", p.stacks);
        assert_eq!(nodes[0].calls, 2);
        assert_eq!(p.ticks, 2);
        assert_eq!(
            p.spans.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(),
            ["tick 1", "tick 1"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A platform with the game's files in memory, a clock that moves 3 ms
    /// each time it is read, and a note of every save: the core needs
    /// nothing else.
    #[derive(Default)]
    struct Memory {
        files: std::collections::BTreeMap<PathBuf, Vec<u8>>,
        clock: std::cell::Cell<Duration>,
        saved: std::rc::Rc<std::cell::RefCell<Vec<(String, Option<Value>)>>>,
    }

    impl crate::platform::Disk for Memory {
        fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
            self.files.get(path).cloned().ok_or_else(|| std::io::ErrorKind::NotFound.into())
        }

        fn list(&self, dir: &Path) -> std::io::Result<Vec<PathBuf>> {
            let mut out: Vec<PathBuf> =
                self.files.keys().filter_map(|p| p.strip_prefix(dir).ok()?.components().next().map(|c| dir.join(c))).collect();
            out.dedup();
            if out.is_empty() { Err(std::io::ErrorKind::NotFound.into()) } else { Ok(out) }
        }

        fn meta(&self, path: &Path) -> Option<crate::platform::Meta> {
            let file = self.files.get(path);
            (file.is_some() || self.files.keys().any(|p| p.starts_with(path))).then(|| crate::platform::Meta {
                dir: file.is_none(),
                modified: None,
                len: file.map_or(0, |b| b.len() as u64),
            })
        }
    }

    impl Platform for Memory {
        fn now(&self) -> Duration {
            let t = self.clock.get() + Duration::from_millis(3);
            self.clock.set(t);
            t
        }

        fn http_transport(&self) -> Option<Box<dyn crate::http::Transport>> {
            None
        }

        fn saved(&self, slot: &str, data: Option<&Value>) {
            self.saved.borrow_mut().push((slot.to_string(), data.cloned()));
        }
    }

    /// config servers reach init as env.servers, and their hosts the http
    /// allow-list; a game without them has no env.servers.
    #[test]
    fn config_servers_are_in_env_and_the_allow_list() {
        for (cfg, want) in [
            ("  servers: {hall: \"http://localhost:8787\"}\n  http: [api.example.com]\n", json!({"hall": "http://localhost:8787"})),
            ("  http: [api.example.com]\n", Value::Null),
        ] {
            let dir = PathBuf::from("/nowhere/gay-engine-servers-game");
            let mut platform = Memory::default();
            let main = format!("!ys-0\ndefn config()::\n{cfg}\ndefn init(env)::\n  servers:: get(env \"servers\")\n\ndefn update(s in): s\n\ndefn view(s):: []\n");
            platform.files.insert(dir.join("main.ys"), main.into_bytes());
            let mut game = Game::open_on(Box::new(platform), &dir, 1, Saves::memory(Map::new()), Value::Null, Value::Null).unwrap();
            assert!(game.error.is_none(), "{:?}", game.error);
            assert_eq!(game.state()["servers"], want);
            let hosts: &[&str] = if want.is_null() { &["api.example.com"] } else { &["api.example.com", "localhost:8787"] };
            assert_eq!(game.config.http, hosts);
        }
    }

    /// The core reads its game only through the platform: a game that
    /// exists nowhere on disk loads, plays and saves (as the browser's will).
    #[test]
    fn the_core_runs_on_any_platform() {
        let dir = PathBuf::from("/nowhere/gay-engine-memory-game");
        let mut platform = Memory::default();
        for (name, text) in [
            (
                "main.ys",
                "!ys-0\ndefn init(env)::\n  n:: 0\n  items:: game-data(env \"items\")\n  level:: env.scenes.level.n\n  more:: more()\n  platform:: env.platform\n  mode:: env.mode\n\ndefn update(s in):\n  s2 =: assoc(s \"n\" (s.n + 1))\n  save-game: s2 {\"n\" s2.n}\n\ndefn view(s):: []\n",
            ),
            ("src/10-more.ys", "!ys-0\ndefn more(): 42\n"),
            ("data/items.json", "[\"sword\"]"),
            ("scenes/level.yaml", "n: 3\n"),
        ] {
            platform.files.insert(dir.join(name), text.as_bytes().to_vec());
        }
        let saved = platform.saved.clone();
        let mut game = Game::open_on(Box::new(platform), &dir, 1, Saves::memory(Map::new()), Value::Null, Value::Null).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        let state = game.state().clone();
        assert_eq!((&state["items"], &state["level"], &state["more"]), (&json!(["sword"]), &json!(3), &json!(42)), "{state}");
        assert_eq!(state["platform"], "desktop");
        // Unit tests set no command: "run", as a bundle runs.
        assert_eq!(state["mode"], "run");
        assert_eq!(["run", "edit", "replay", "shot", "movie", "vfx-strip", "dump", "test"].map(mode_of), ["run", "run", "replay", "shot", "shot", "shot", "shot", "test"]);
        game.update(&Input::default().to_json(1.0 / 60.0, 0));
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["n"], 1);
        assert_eq!(*saved.borrow(), vec![("main".to_string(), Some(json!({"n": 1})))]);
        // Time is the platform's: the update's runtime call took 3 ms on this clock.
        assert_eq!(game.ys_time, Duration::from_millis(3));
        // Nothing changed, so nothing reloads.
        assert!(!game.poll_reload());
        assert!(!game.poll_scenes());
    }

    /// A transport that only records what it is asked to send.
    struct Recorder(std::sync::Arc<std::sync::Mutex<Vec<crate::http::Request>>>);
    impl crate::http::Transport for Recorder {
        fn send(&self, req: crate::http::Request, _reply: Box<dyn FnOnce(crate::http::Answer) + Send>) {
            self.0.lock().unwrap().push(req);
        }
    }

    /// Online, an `http` effect goes out once its tick is settled and from
    /// one player only (`"from"`, default 0); the answer reaches nobody.
    /// Offline games send and answer as before.
    #[test]
    fn online_http_is_sent_once_by_one_player_when_settled() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-online-http-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("main.ys"),
            "!ys-0\n\
             defn config():: {http: [api.example.com]}\n\
             defn init(env):: {n: 0}\n\
             defn update(s in):\n  s2 =: assoc(s \"n\" inc(s.n))\n  \
               cond:\n    (s2.n == 2): fx(s2 hash-map(\"http\" \"post\" \"url\" \"https://api.example.com/run\" \"body\" s2))\n    else: s2\n\
             defn view(s): vector()\n",
        )
        .unwrap();
        let input = |t: u64| json!({"dt": 1.0 / 60.0, "tick": t});
        let open = |net: Value| {
            let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let mut game = Game::open_net(&dir, 1, Saves::memory(Map::new()), net).unwrap();
            assert!(game.error.is_none(), "{:?}", game.error);
            game.http.live = true;
            game.http.transport = Some(Box::new(Recorder(sent.clone())));
            (game, sent)
        };
        // Rollback: nothing goes out on a guess or a re-run, and only
        // player 0 sends the tick once it is confirmed.
        for me in [0, 1] {
            let (mut game, sent) = open(json!({"me": me, "players": 2}));
            game.update(&input(0));
            game.snap(1).unwrap();
            let fx = game.advance(&input(1));
            assert!(fx.iter().any(crate::http::is_effect), "the request waits for its tick: {fx:?}");
            game.load(1).unwrap();
            let fx = game.advance(&input(1)); // the re-simulation
            assert!(sent.lock().unwrap().is_empty(), "nothing on a guess");
            let rest = game.commit_saves(fx);
            assert!(!rest.iter().any(crate::http::is_effect));
            assert_eq!(sent.lock().unwrap().len(), usize::from(me == 0), "player {me}");
            if me == 0 {
                assert_eq!(sent.lock().unwrap()[0].url, "https://api.example.com/run");
            }
            assert!(!game.http_waiting(), "no answer is delivered");
        }
        // Lockstep: every tick is settled, so the update sends it.
        for (me, n) in [(0, 1), (1, 0)] {
            let (mut game, sent) = open(json!({"me": me, "players": 2}));
            game.update(&input(0));
            game.update(&input(1));
            assert_eq!(sent.lock().unwrap().len(), n, "lockstep player {me}");
            assert!(!game.http_waiting());
        }
        // While the relay's log replays after a rejoin, nothing is sent again.
        let (mut game, sent) = open(json!({"me": 0, "players": 2}));
        game.catching_up = true;
        game.update(&input(0));
        game.update(&input(1));
        assert!(sent.lock().unwrap().is_empty());
        // Offline: unchanged, the request is sent as before.
        let (mut game, sent) = open(Value::Null);
        game.update(&input(0));
        game.update(&input(1));
        game.http_waiting(); // pumps: offline requests go out from here
        assert_eq!(sent.lock().unwrap().len(), 1);
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    #[test]
    fn game_update_input_matches_update_json() {
        let _g = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = Path::new("games/pong");
        let mut g_ysc = Game::open_net(dir, 1, Saves::default(), Value::Null).unwrap();
        let mut g_json = Game::open_net(dir, 1, Saves::default(), Value::Null).unwrap();
        assert!(g_ysc.error.is_none(), "{:?}", g_ysc.error);
        assert!(g_json.error.is_none(), "{:?}", g_json.error);
        // `run` keeps states for time travel, and so takes this path with a history.
        g_ysc.history = 10;
        g_json.history = 10;

        let dt = 1.0 / 60.0;
        let mut inp = Input::default();
        for tick in 0..5u64 {
            if tick == 1 {
                inp.key("w".into(), true);
                inp.move_mouse(100.0, 200.0);
            } else if tick == 2 {
                inp.clear_edges();
                inp.key("w".into(), false);
            }
            let fx_ysc = g_ysc.update_input(&inp, dt);
            let json_inp = inp.to_json(dt, tick);
            let fx_json = g_json.update(&json_inp);
            assert_eq!(fx_ysc, fx_json);
            assert_eq!(g_ysc.view, g_json.view);
            assert_eq!(g_ysc.state(), g_json.state());
            assert!(g_ysc.last_kept.is_some());
        }
        // Time travel works from a state the fast path kept.
        let kept = g_ysc.kept.front().copied().unwrap();
        g_ysc.restore(kept, 1);
        assert!(g_ysc.error.is_none(), "{:?}", g_ysc.error);
    }

    #[test]
    fn profile_names_game_and_prelude_places() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("games/pong");
        let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
        game.profile(true);
        for _ in 0..3 {
            game.update(&json!({"dt": 1.0 / 60.0}));
        }
        assert!(game.error.is_none(), "{:?}", game.error);
        let rows = game.profile_take();
        let row = |n: &str| rows.iter().find(|r| r.name == n).unwrap_or_else(|| panic!("no {n}: {rows:?}"));
        let src = std::fs::read_to_string(dir.join("main.ys")).unwrap();
        let line = src.lines().position(|l| l.starts_with("defn update(")).unwrap() as u32 + 1;
        assert_eq!((row("update").file.as_str(), row("update").line, row("update").calls), ("main.ys", line, 3));
        assert!(row("clamp").file.starts_with("prelude/"), "{:?}", row("clamp"));
        assert_eq!(row("engine-tick").file, "engine");
        assert!(game.profile_take().is_empty());
        // The call tree: update under the engine's tick, with its place.
        assert!(game.profile_trace(true));
        game.update(&json!({"dt": 1.0 / 60.0}));
        let p = game.profile_take_all();
        assert_eq!(p.ticks, 1);
        let i = p.stacks.iter().position(|n| n.name == "update").unwrap();
        let parent = p.stacks[i].parent.map(|q| p.stacks[q].name.as_str());
        assert_eq!((parent, p.stacks[i].line), (Some("engine-tick"), line));
        assert!(
            p.folded()
                .contains(&format!("engine-tick engine;update main.ys:{line}"))
        );
        assert_eq!(p.spans.len(), 1);
        assert!(p.calls.iter().any(|c| c.0 == i));
    }
}

#[cfg(test)]
mod view_draw {
    use super::*;
    use std::time::Instant;
    /// What a view draws, with no textures: (texture, shader, clip, vertex
    /// bytes) per batch, and the problems.
    fn drawn<'v, N: crate::node::Node<'v>>(view: impl IntoIterator<Item = N>) -> (Vec<(u32, u32, Option<[f32; 4]>, Vec<u8>)>, Vec<String>) {
        let mut tex = crate::draw::NoTextures;
        let mut b = crate::draw::Builder::new(&mut tex);
        b.record_ids();
        let problems = view.into_iter().filter_map(|c| b.command(c).err()).collect();
        let batches = b
            .batches
            .iter()
            .map(|x| (x.texture, x.shader, x.clip, bytemuck::cast_slice(&x.verts).to_vec()))
            .collect();
        (batches, problems)
    }

    /// Every game draws the same from its ysc view as from that view's JSON.
    #[test]
    fn games_draw_the_same_from_ysc_values_as_from_json() {
        let _g = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut dirs: Vec<_> = std::fs::read_dir("games").unwrap().flatten().map(|e| e.path()).filter(|p| p.join("main.ys").exists()).collect();
        dirs.sort();
        let mut checked = 0;
        for dir in dirs {
            let mut game = Game::open_net(&dir, 1, Saves::default(), Value::Null).unwrap();
            assert!(game.error.is_none(), "{}: {:?}", dir.display(), game.error);
            let mut input = Input::default();
            for tick in 0..20 {
                input.move_mouse(10.0 * tick as f32, 5.0 * tick as f32);
                game.update_input(&input, 1.0 / 60.0);
            }
            assert!(game.error.is_none(), "{}: {:?}", dir.display(), game.error);
            let View::Ysc(_) = &game.view else { panic!("{}: not a ysc view", dir.display()) };
            let json = game.view.to_json();
            assert_eq!(drawn(game.view.nodes()), drawn(json.iter()), "{}", dir.display());
            // And from the bytes the browser's renderer gets (src/packed.rs).
            let View::Ysc(v) = &game.view else { unreachable!() };
            let mut bytes = Vec::new();
            gay_ys_host::pack::pack(v, &mut bytes);
            assert_eq!(drawn(crate::packed::commands(&bytes)), drawn(json.iter()), "{} packed", dir.display());
            checked += 1;
        }
        assert!(checked >= 20, "{checked} games");
    }

    #[test]
    #[ignore]
    fn view_breakdown() {
        let _g = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let ys = Ys::open().unwrap();
        let ysc = ys.ysc();
        let game = "defn update(s i): clojure::core/update(s \"tick\" inc)\ndefn view(s): mapv(fn([e] {\"rect\" [e.x e.y 4 4] \"color\" \"red\"}) s.ents)\n";
        ys.eval(&format!("!ys-0\n{PRELUDE}{game}{DRIVER}\n=>: nil\n")).unwrap();
        for n in [1000usize, 5000] {
            let ents: Vec<Value> = (0..n).map(|i| json!({"x": i as f64 * 1.5, "y": 2.0, "vx": 1.0, "vy": -1.0, "hp": 10, "kind": "slime"})).collect();
            let quoted = serde_json::to_string(&json!({"tick": 0, "seed": 1, "ents": ents}).to_string()).unwrap();
            ys.eval(&format!("!ys-0\n=>: engine-set-state(ys::v0::json/load({quoted}))\n")).unwrap();
            let mut input = json!({});
            crate::fill_input(&mut input, 1.0 / 60.0, 0);
            let inp = gay_ys_host::gay_ys::value::from_json(&input);
            let (mut tc, mut tj, mut td, mut tv) = (0.0, 0.0, 0.0, 0.0);
            let reps = 200;
            for _ in 0..reps {
                let t = Instant::now();
                let r = ysc.call_values("engine-tick", std::slice::from_ref(&inp)).unwrap();
                tc += t.elapsed().as_secs_f64();
                let t = Instant::now();
                let j = ysc_to_json(&r);
                tj += t.elapsed().as_secs_f64();
                let t = Instant::now();
                let mut tex = crate::draw::NoTextures;
                let mut b = crate::draw::Builder::new(&mut tex);
                for c in j["view"].as_array().unwrap() { let _ = b.command(c); }
                drop(b);
                drop(j);
                td += t.elapsed().as_secs_f64();
                let t = Instant::now();
                let YscValue::Map(m) = &r else { panic!() };
                let view = crate::view::View::Ysc(m.get(&YscValue::str("view")).unwrap().clone());
                let mut b = crate::draw::Builder::new(&mut tex);
                for c in view.nodes() { let _ = b.command(c); }
                drop(b);
                tv += t.elapsed().as_secs_f64();
            }
            let k = 1000.0 / reps as f64;
            eprintln!("n={n} call {:.2} ms  to_json {:.2} ms  draw json {:.2} ms  draw ysc {:.2} ms", tc * k, tj * k, td * k, tv * k);
        }
    }
}
