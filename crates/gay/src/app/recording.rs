//! Input recordings: writing them while playing and reading them for replays.

use super::*;
use gay_core::{game, platform};

/// Recording format (JSON lines): first line {"format": 1, "engine":
/// "0.1.0", "seed": N, "saves": {...}, "scenes": "hash"}, then one input per
/// update. "format" is `version::RECORDING_FORMAT` (missing is 1, a newer one
/// is refused), "engine" the version that recorded it (only shown). "saves" holds the save slots
/// the game started with, "scenes" a hash of its scene and prefab files,
/// "locales" the player's languages (`tr` text can reach the state),
/// "platform" `env.platform` where that was not "desktop" (a page's game played by `gay mcp`),
/// "packs" the id of its package files (`package::Lock::id`, null for none),
/// "code" a hash of its code and data files (`Game::code_hash`), "version"
/// the game's own version, when its config has one.
/// "params" the start parameters (`env.params`), when there were some.
/// A `.jsonl.gz` is the same, gzip'd (what a `take` saves).
/// An online game's header also has "net" ({"me": n, "players": n}, what
/// init saw as env.net), and its inputs are the merged ones, with "players".
pub(crate) struct Recording {
    pub seed: u64,
    pub saves: Saves,
    pub net: Value,
    pub inputs: VecDeque<Value>,
    /// Hash of the scene and prefab files the recording started with (see
    /// crates/gay-core/src/scenes.rs). Older recordings don't have one.
    pub scenes: Option<String>,
    /// Runtime version that recorded this file (`"ysc 0.1.0"`; `"libys"` from 0.2 and before).
    pub runtime: Option<String>,
    /// The player's languages when it was recorded. Older recordings don't
    /// have them.
    pub locales: Option<Vec<String>>,
    /// `env.platform`, when it was not recorded on the desktop.
    pub platform: Option<String>,
    /// `env.params` it started with.
    pub params: serde_json::Map<String, Value>,
    /// The id of the package files it was recorded with (Some(None): the
    /// game had none). Recordings from before 0.3 don't say.
    pub packs: Option<Option<String>>,
    /// `Game::code_hash`. Recordings from before 0.7 don't have it.
    pub code: Option<String>,
    /// The game's own version, for the warning when its code differs.
    pub version: Option<String>,
}

/// The header of a recording of `game`, which started from the slots `saves`.
pub(crate) fn recording_head(game: &Game, saves: &Value) -> Value {
    let mut head = json!({
        "format": gay_formats::version::RECORDING_FORMAT,
        "engine": gay_formats::version::VERSION,
        "runtime": game.runtime_version(),
        "seed": game.seed,
        "saves": saves,
        "scenes": game.scenes.hash(),
        "code": game.code_hash(),
        "packs": gay_formats::package::game_packs(&game.dir, &game::wanted_plugins(&platform::Native, &game.dir).0),
        "locales": game::player_locales(),
    });
    if let Some(v) = &game.config.version {
        head["version"] = json!(v);
    }
    if let Some(p) = game::played_on().filter(|p| *p != "desktop") {
        head["platform"] = json!(p);
    }
    if !game.params.is_empty() {
        head["params"] = Value::Object(game.params.clone());
    }
    if !game.net.is_null() {
        head["net"] = game.net.clone();
    }
    head
}

impl Recording {
    /// Say what differs between the game and the one recorded, since the
    /// replay may then play out differently.
    pub fn check(&self, game: &Game) {
        self.check_code(game);
        self.check_scenes(game);
        self.check_packs(game);
        self.check_runtime(game);
    }

    fn check_code(&self, game: &Game) {
        if let Some(h) = &self.code
            && *h != game.code_hash() {
            let of = match (&self.version, &game.config.version) {
                (Some(a), b) if Some(a) != b.as_ref() => format!(" (recorded on version {a}, this is {})", b.as_deref().unwrap_or("unversioned")),
                _ => String::new(),
            };
            gay_formats::note!("warning: the game's code or data files changed since this was recorded{of}, so the replay may differ");
        }
    }

    /// Say so when the game's scene files are not the ones recorded with:
    /// the replay starts from today's files, so it may play out differently.
    fn check_scenes(&self, game: &Game) {
        if let Some(h) = &self.scenes
            && *h != game.scenes.hash() {
            gay_formats::note!("warning: the scene files changed since this was recorded, so the replay may differ");
        }
    }

    /// Say so when the game's packages (plugins.lock) are not the ones
    /// recorded with: their files reach the state, so it may play out
    /// differently.
    fn check_packs(&self, game: &Game) {
        if let Some(rec) = &self.packs
            && *rec != gay_formats::package::game_packs(&game.dir, &game::wanted_plugins(&platform::Native, &game.dir).0) {
            gay_formats::note!("warning: the game's packages (plugins.lock) changed since this was recorded, so the replay may differ");
        }
    }

    /// Warn when replaying on a different runtime than the one that recorded it.
    fn check_runtime(&self, game: &Game) {
        if let Some(rt) = &self.runtime {
            let have = game.runtime_version();
            if *rt != have {
                gay_formats::note!("warning: recorded on {rt}, replaying on {have}; behavior may differ");
            }
        }
    }
}

pub(crate) fn read_recording(path: &Path) -> Result<Recording> {
    parse_recording(&std::fs::read(path).with_context(|| format!("opening {}", path.display()))?, path)
}

/// `path` names it in errors.
pub(crate) fn parse_recording(bytes: &[u8], path: &Path) -> Result<Recording> {
    let gay_formats::load_archive::RecordingFile(gay_formats::load::Recording { head, inputs }) =
        gay_formats::load::load::<gay_formats::load_archive::RecordingFile>(bytes).with_context(|| format!("reading {}", path.display()))?;
    gay_formats::version::check_format(&path.display().to_string(), &head, gay_formats::version::RECORDING_FORMAT)?;
    let seed = head.get("seed").and_then(Value::as_u64).context("recording header needs a seed")?;
    let saves = Saves::memory(head.get("saves").and_then(Value::as_object).cloned().unwrap_or_default());
    let inputs = VecDeque::from(inputs);
    let net = head.get("net").cloned().unwrap_or(Value::Null);
    let scenes = head.get("scenes").and_then(Value::as_str).map(str::to_string);
    let runtime = head.get("runtime").and_then(Value::as_str).map(str::to_string);
    let locales = head.get("locales").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect());
    let packs = head.get("packs").map(|p| p.as_str().map(str::to_string));
    let text = |k: &str| head.get(k).and_then(Value::as_str).map(str::to_string);
    Ok(Recording { seed, saves, net, inputs, scenes, runtime, locales, platform: text("platform"), params: game::params::from_head(&head), packs, code: text("code"), version: text("version") })
}

//--------------------------------------------------------------------- CLI
