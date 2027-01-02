//! Every key a game's `config()` may return: its type, the release it
//! arrived in, whether it may change on a hot reload, and what it does.
//!
//! Keys on one subject sit in a group ([`GROUPS`]): `window: {zoom: 2}`. A
//! game writes the grouped form; [`flat`] turns it into the one flat map of
//! [`Key::name`]s the engine's readers use. A grouped key written at the top
//! level, as before the groups, is an error that says where it went ([`moved`]).
//!
//! [`check`] reads a config map against the table and returns warnings:
//! keys it doesn't know (with "did you mean" for near names), values of the
//! wrong type, and keys newer than the game's `engine:`. Warnings never stop
//! a game: a game made for a newer engine may use keys this one doesn't
//! know, and docs/stability.md promises old engines ignore them.
//!
//! Adding a key: add a row with [`UNRELEASED`] as its version
//! (cargo xtask release writes the version in at the next release), read it in
//! `game::Config::read` or wherever it is used, and list it in docs/game-api.md's
//! config block (a test checks both ways). A key of a group is wrapped in
//! `within("<group>", key(..))`. The browser's reader is
//! `web/engine.js` until web-unify moves it into Rust; a test checks it reads
//! only keys listed here.

use serde::Deserialize;
use serde_json::{Map, Value};

/// `since` for a key added after the last release. cargo xtask release
/// writes the new version in its place in each row of [`KEYS`].
pub const UNRELEASED: &str = "unreleased";

/// The shape a key's value should have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Text,
    /// A whole number, 0 or more.
    Whole,
    Number,
    /// A number, or `auto`.
    NumberOrAuto,
    Bool,
    /// A colour: a name or `#rrggbb[aa]`, or a list of numbers.
    Color,
    /// A list of names.
    Names,
    /// One name, or a list of them.
    NameOrNames,
    /// A map of names to anything.
    Map,
    /// `fonts`: names, or maps like `{name: mono, fallback: [huninn]}`.
    Fonts,
}

/// A [`flat`] config(), each key as the type the table says. Every key
/// may be left out or `null`. Unknown keys are ignored here ([`check`] names
/// them) and a value that doesn't fit is left out by [`read_game`], so one
/// wrong key never costs the others.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GameFile {
    pub title: Option<String>,
    pub about: Option<String>,
    pub id: Option<String>,
    pub version: Option<String>,
    pub app_id: Option<String>,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub tick_rate: Option<u64>,
    pub wake: Option<Vec<String>>,
    pub background: Option<Color>,
    pub fonts: Option<Vec<Font>>,
    pub scale: Option<String>,
    pub filter: Option<String>,
    pub hdr: Option<bool>,
    pub resizable: Option<bool>,
    pub fullscreen: Option<bool>,
    pub zoom: Option<Zoom>,
    pub icon: Option<String>,
    pub transparent: Option<bool>,
    pub decorations: Option<bool>,
    pub always_on_top: Option<bool>,
    pub click_through: Option<bool>,
    pub window_moves: Option<bool>,
    pub floating: Option<bool>,
    pub take: Option<bool>,
    pub relay: Option<String>,
    pub netcode: Option<String>,
    pub rollback_window: Option<u64>,
    pub seats: Option<String>,
    pub max_players: Option<u64>,
    pub http: Option<Names>,
    pub shared: Option<Names>,
    pub servers: Option<Map<String, Value>>,
    pub buses: Option<Map<String, Value>>,
    pub secrets: Option<String>,
    pub engine: Option<String>,
    pub memory_limit: Option<u64>,
    pub default_locale: Option<String>,
    pub vfx_quality: Option<f64>,
    pub history: Option<u64>,
    pub performance_record: Option<bool>,
    pub assets: Option<Map<String, Value>>,
    pub plugins: Option<Map<String, Value>>,
    pub requires: Option<Vec<String>>,
}

/// `zoom`: a number, or `auto`.
#[derive(Debug, Deserialize)]
#[serde(untagged, expecting = "a number or auto")]
pub enum Zoom {
    Number(f64),
    Auto(AutoWord),
}

/// The word `auto`.
#[derive(Debug, Deserialize)]
pub enum AutoWord {
    #[serde(rename = "auto")]
    Auto,
}

/// `background`: a name or `#rrggbb[aa]`, or a list of numbers.
#[derive(Debug, Deserialize)]
#[serde(untagged, expecting = "a colour like '#101018', or a list of numbers")]
pub enum Color {
    Name(String),
    Parts(Vec<f64>),
}

/// An entry of `fonts`: a name, or `{name: mono, fallback: [huninn]}`.
#[derive(Debug, Deserialize)]
#[serde(untagged, expecting = "a name, or a map like {name: mono, fallback: [huninn]}")]
pub enum Font {
    Name(String),
    Spec(FontSpec),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FontSpec {
    pub name: String,
    pub fallback: Option<Vec<String>>,
}

/// `http`: one name, or a list of them.
#[derive(Debug, Deserialize)]
#[serde(untagged, expecting = "a name or a list of names")]
pub enum Names {
    One(String),
    Many(Vec<String>),
}

/// Read a config() map, made [`flat`], as a [`GameFile`], with a message for each key whose
/// value doesn't fit (that key is left out: the game uses its default).
pub fn read_game(v: &Value) -> (GameFile, Vec<String>) {
    crate::serde_read::read_each("config()", "", v)
}

/// One config key.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    /// Its name in the flat map ([`flat`]): the one it is written with,
    /// except `window: moves` (`window-moves`) and `http: hosts` (`http`).
    pub name: &'static str,
    /// The group it is written in and its name there, or None at the top level.
    pub place: Option<(&'static str, &'static str)>,
    pub ty: Type,
    /// The first release that reads it, or [`UNRELEASED`].
    pub since: &'static str,
    /// Read once when the game starts: a hot reload that changes it keeps
    /// the first value and says a restart is needed.
    pub start_only: bool,
    /// An older engine that ignores this key would play the game wrongly
    /// (not just look different), so a game using it should say `engine:`
    /// even when it says nothing else.
    pub needs_engine: bool,
    /// One line on what it does (for tools; docs/game-api.md says more).
    pub doc: &'static str,
}

const fn key(name: &'static str, ty: Type, since: &'static str, doc: &'static str) -> Key {
    Key { name, place: None, ty, since, start_only: false, needs_engine: false, doc }
}

const fn start_only(k: Key) -> Key {
    Key { start_only: true, ..k }
}

const fn at(group: &'static str, name: &'static str, k: Key) -> Key {
    Key { place: Some((group, name)), ..k }
}

const fn within(group: &'static str, k: Key) -> Key {
    at(group, k.name, k)
}

impl Key {
    /// How a game's author names it: `title`, `window.zoom`.
    pub fn path(&self) -> String {
        match self.place {
            Some((g, n)) => format!("{g}.{n}"),
            None => self.name.to_string(),
        }
    }

    /// Its value in a config() as written.
    fn get<'a>(&self, config: &'a Value) -> Option<&'a Value> {
        match self.place {
            Some((g, n)) => config.get(g)?.get(n),
            None => config.get(self.name),
        }
    }

    fn set(&self, config: &mut Map<String, Value>, v: Value) {
        let (map, name) = match self.place {
            None => (config, self.name),
            Some((g, n)) => {
                let group = config.entry(g).or_insert(Value::Null);
                if !group.is_object() {
                    *group = Value::Object(Map::new());
                }
                let Some(m) = group.as_object_mut() else { return };
                (m, n)
            }
        };
        if v.is_null() {
            map.remove(name);
        } else {
            map.insert(name.to_string(), v);
        }
    }
}

/// The groups: maps of the keys whose [`Key::place`] names them.
/// `needs_engine`: without what is in `online` and `http`, a game plays wrongly.
pub const GROUPS: &[Key] = &[
    key("window", Type::Map, "0.8.0", "the desktop window"),
    key("graphics", Type::Map, "0.8.0", "how the picture is drawn"),
    Key { needs_engine: true, ..key("online", Type::Map, "0.8.0", "online play") },
    Key { needs_engine: true, ..key("http", Type::Map, "0.8.0", "what the http effect may reach") },
    key("package", Type::Map, "0.8.0", "the game's name and version for packages and the system"),
    key("run", Type::Map, "0.8.0", "limits and records of a run"),
];

/// Every key, in docs/game-api.md's order.
pub const KEYS: &[Key] = &[
    key("title", Type::Text, "0.1.0", "the window title; online, players of the same title meet"),
    key("about", Type::Text, "0.4.0", "a sentence or two on the game, for game lists (the browser studio's)"),
    within("package", key("id", Type::Text, "0.5.0", "<domain>/<name>, such as bogay.dev/farm: the game's full name, which signs its game package; app-id is made from it")),
    within("package", key("version", Type::Text, "0.5.0", "the game's own version, such as 1.2.0, for game packages")),
    within("package", key("app-id", Type::Text, "0.5.0", "a reverse-DNS name like dev.example.farm: the system's name for the game, which its notifications come from")),
    key("width", Type::Whole, "0.1.0", "logical canvas width (800)"),
    key("height", Type::Whole, "0.1.0", "logical canvas height (600)"),
    key("tick-rate", Type::Whole, "0.1.0", "updates per second (60); 0 is turn-based"),
    key("wake", Type::Names, "0.1.0", "what else wakes a turn-based game: mouse-move, resize"),
    key("background", Type::Color, "0.1.0", "the clear colour"),
    key("fonts", Type::Fonts, "0.1.0", "TTF fonts the browser loads, and each one's fallback fonts"),
    key("scale", Type::Text, "0.1.0", "fit, integer or stretch"),
    within("graphics", key("filter", Type::Text, "0.2.0", "nearest or linear sprite sampling")),
    within("graphics", key("hdr", Type::Bool, "0.4.0", "draw in 16-bit float colour: colours past white are kept for bloom and post: tonemap")),
    within("window", key("resizable", Type::Bool, "0.1.0", "the logical size follows the window")),
    within("window", key("fullscreen", Type::Bool, "0.1.0", "start in borderless fullscreen")),
    within("window", start_only(key("zoom", Type::NumberOrAuto, "0.1.0", "the window starts at width x height times this; auto: the biggest whole zoom that fits the screen"))),
    within("window", key("icon", Type::Text, "0.2.0", "assets/<name>.png is the window icon")),
    within("window", start_only(key("transparent", Type::Bool, "0.4.0", "the window is see-through where the frame is: give background an alpha below 1"))),
    within("window", key("decorations", Type::Bool, "0.4.0", "false: the window has no title bar or border")),
    within("window", key("always-on-top", Type::Bool, "0.4.0", "the window stays above other windows")),
    within("window", key("click-through", Type::Bool, "0.4.0", "clicks go through the window to what is under it")),
    at("window", "moves", start_only(key("window-moves", Type::Bool, "0.4.0", "the game reads and moves its windows on the desktop (input.windows); Linux runs it through X11"))),
    within("window", start_only(key("floating", Type::Bool, "0.9.0", "a small window without a frame that stays above the others and places itself, for a desktop pet (moves, always-on-top and no decorations in one)"))),
    within("run", start_only(key("take", Type::Bool, "0.7.0", "a desktop run keeps its inputs since the start, for the take effect (docs/takes.md)"))),
    within("online", start_only(key("relay", Type::Text, "0.1.0", "start in this relay's lobby"))),
    within("online", start_only(key("netcode", Type::Text, "0.2.0", "online: lockstep (default) or rollback (ysc)"))),
    within("online", start_only(key("rollback-window", Type::Whole, "0.2.0", "ticks a rollback game may run on guessed inputs (8)"))),
    within("online", start_only(key("seats", Type::Text, "0.3.0", "online: fixed (default) or open (players join and leave while it plays)"))),
    within("online", start_only(key("max-players", Type::Whole, "0.3.0", "with seats: open, the most players a room takes (8)"))),
    at("http", "hosts", key("http", Type::NameOrNames, "0.2.0", "hosts the http effect may reach")),
    within("package", key("shared", Type::Names, "0.7.0", "the shared-state keys a hosted world asks its hub to write: gay bundle --sign signs them into its release statement's wants (docs/plugins/world-update.md)")),
    within("http", key("servers", Type::Map, "0.4.0", "the game's servers by name, each an address (env.servers); --server or ?server.NAME= points one elsewhere, and http may reach them")),
    key("buses", Type::Map, "0.6.0", "audio buses by name, each with a parent, volume, effects, duck, sends and meter (docs/prelude/sound.md, Buses)"),
    key("secrets", Type::Text, "0.3.0", "passkey: the browser unlocks the secret effect's secrets with a passkey (WebAuthn PRF)"),
    key("engine", Type::Text, "0.1.0", "the GAY Engine version the game was made for"),
    within("run", key("memory-limit", Type::Whole, "0.2.0", "MB the game may use (ysc)")),
    key("default-locale", Type::Text, "0.2.0", "the language of lang/*.yaml every key has"),
    within("graphics", key("vfx-quality", Type::Number, "0.2.0", "the share of cosmetic particles drawn, 0 to 1")),
    within("run", key("history", Type::Whole, "0.2.0", "states `run` keeps for time travel, 0 for none (600)")),
    within("run", key("performance-record", Type::Bool, "0.7.0", "the game may read engine://performance.json, how it ran on this machine")),
    key("assets", Type::Map, "0.2.0", "override: plugin files replaced by the game's (docs/plugins.md)"),
    key("plugins", Type::Map, "0.2.0", "each plugin's settings, read with plugin-config (docs/plugins.md)"),
    // Not start-only: a fixed list on hot reload lets a refused game start.
    // needs_engine: an older engine ignores it and starts a game it can't run.
    Key { needs_engine: true, ..key("requires", Type::Names, "0.2.0", "capabilities the game can't run without (docs/game-api.md, config)") },
];

#[cfg(test)]
fn find(name: &str) -> Option<&'static Key> {
    KEYS.iter().find(|k| k.name == name)
}

fn is_group(name: &str) -> bool {
    GROUPS.iter().any(|g| g.name == name)
}

/// `config`, as a game wrote it, with each group's keys in one flat map under
/// their [`Key::name`]s. What isn't in the table is left out of a group and
/// kept at the top level.
pub fn flat(config: &Value) -> Value {
    let Some(m) = config.as_object() else { return config.clone() };
    let mut out: Map<String, Value> = m.iter().filter(|(k, _)| !is_group(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    for k in KEYS.iter().filter(|k| k.place.is_some()) {
        if let Some(v) = k.get(config) {
            out.insert(k.name.to_string(), v.clone());
        }
    }
    Value::Object(out)
}

/// The keys `config` still has at the top level that are in a group now, and
/// what to write instead: `zoom, icon moved: write window: {zoom: 2, icon: icon}`.
/// None when there are none. Playing on with a warning would start a game
/// without its netcode or its http hosts, so this one is an error.
pub fn moved(config: &Value) -> Option<String> {
    let m = config.as_object()?;
    let mut names = Vec::new();
    let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
    for k in KEYS {
        let Some((g, n)) = k.place else { continue };
        let Some(v) = m.get(k.name) else { continue };
        // `http` was the list of hosts, and is a group of that name now.
        if is_group(k.name) && (v.is_object() || v.is_null()) {
            continue;
        }
        names.push(k.name);
        let item = format!("{n}: {}", as_yaml(v));
        match groups.iter_mut().find(|(name, _)| *name == g) {
            Some((_, items)) => items.push(item),
            None => groups.push((g, vec![item])),
        }
    }
    if names.is_empty() {
        return None;
    }
    let write: Vec<String> = groups.iter().map(|(g, items)| format!("{g}: {{{}}}", items.join(", "))).collect();
    Some(format!("{} moved: write {} (docs/game-api.md, config)", names.join(", "), write.join(" and ")))
}

/// A value as an author may write it in a flow map: plain text without
/// quotes where YAML reads it back as the same text.
fn as_yaml(v: &Value) -> String {
    match v {
        Value::String(s)
            if s.starts_with(|c: char| c.is_ascii_alphabetic())
                && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
                && !matches!(s.to_lowercase().as_str(), "true" | "false" | "null" | "yes" | "no" | "on" | "off") =>
        {
            s.clone()
        }
        Value::Array(a) => format!("[{}]", a.iter().map(as_yaml).collect::<Vec<_>>().join(", ")),
        Value::Object(_) => "{..}".to_string(),
        other => short(other),
    }
}

/// What is wrong with a config map as written, one message each, worded for
/// the game's author. `engine` is this engine's version (for the `since` check).
pub fn check(v: &Value) -> Vec<String> {
    check_against(v, crate::version::VERSION)
}

fn check_against(v: &Value, have: &str) -> Vec<String> {
    check_with(v, have, KEYS, GROUPS)
}

fn check_with(v: &Value, have: &str, keys: &'static [Key], groups: &'static [Key]) -> Vec<String> {
    let map = match v {
        Value::Null => return Vec::new(),
        Value::Object(m) => m,
        other => return vec![format!("config() should return a map of settings, not {}", short(other))],
    };
    let mut out: Vec<String> = read_game(&flat(v)).1.into_iter().map(|m| format!("{}: using the default", with_path(&m, keys))).collect();
    let unknown = |path: String, within: Option<&str>| match near(&path, within) {
        Some(n) => format!("unknown key {path:?}: did you mean {n:?}?"),
        None => format!("unknown key {path:?}: this engine ignores it (a newer engine may know it)"),
    };
    for (name, value) in map {
        if let Some(g) = groups.iter().find(|g| g.name == name) {
            out.extend(newer(v, g, name, have));
            match value {
                Value::Null => {}
                Value::Object(m) => {
                    for n in m.keys() {
                        match keys.iter().find(|k| k.place == Some((g.name, n.as_str()))) {
                            // A key as old as its group or older came with it.
                            Some(k) => {
                                let since = |k: &Key| crate::version::parse(k.since);
                                if since(g).is_some() && since(k) > since(g) {
                                    out.extend(newer(v, k, &k.path(), have));
                                }
                            }
                            None => out.push(unknown(format!("{name}.{n}"), Some(name))),
                        }
                    }
                }
                other => out.push(format!("config(): {name} is a group of settings, not {}: ignored", short(other))),
            }
        } else if let Some(k) = keys.iter().find(|k| k.name == name) {
            // One that belongs in a group is moved()'s error.
            if k.place.is_none() {
                out.extend(newer(v, k, name, have));
            }
        } else {
            out.push(unknown(name.clone(), None));
        }
    }
    out
}

/// A warning when `config`'s `engine:` lets in an engine from before `k`
/// (`path`: how the author names it).
fn newer(config: &Value, k: &Key, path: &str, have: &str) -> Option<String> {
    let since = crate::version::parse(k.since)?;
    // A key this engine has but its own release predates can't happen,
    // except in a build between releases; say nothing then.
    if crate::version::parse(have).is_some_and(|h| since > h) {
        return None;
    }
    let engine = config.get("engine").and_then(Value::as_str).unwrap_or_default();
    match crate::version::parse(engine) {
        Some(e) if e < since => Some(format!(
            "{path} arrived in GAY Engine {}, but engine: says {engine}: set engine: \"{}\" so older engines refuse the game instead of ignoring {path}",
            k.since,
            short_version(k.since)
        )),
        None if k.needs_engine => Some(format!(
            "{path} needs GAY Engine {}: add engine: \"{}\" so older engines refuse the game instead of ignoring {path}",
            k.since,
            short_version(k.since)
        )),
        _ => None,
    }
}

/// [`read_game`]'s message with the key named as the author wrote it:
/// `config(): zoom: ...` is about `window.zoom`.
fn with_path(msg: &str, keys: &[Key]) -> String {
    let Some(rest) = msg.strip_prefix("config(): ") else { return msg.to_string() };
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(rest.len());
    let (name, rest) = rest.split_at(end);
    match keys.iter().find(|k| k.name == name) {
        Some(k) => format!("config(): {}{rest}", k.path()),
        None => msg.to_string(),
    }
}

/// The start-only keys whose value differs between the config the game
/// started with and a reloaded one (both as written): put the first value
/// back in `new` and say so.
pub fn keep_start_only(first: &Value, new: &mut Value) -> Vec<String> {
    let mut out = Vec::new();
    for k in KEYS.iter().filter(|k| k.start_only) {
        let was = k.get(first).cloned().unwrap_or(Value::Null);
        let now = k.get(new).cloned().unwrap_or(Value::Null);
        if was != now
            && let Some(m) = new.as_object_mut()
        {
            out.push(format!("{} changed: it takes effect when the game restarts", k.path()));
            k.set(m, was);
        }
    }
    out
}

/// The path of a known key close to `path`: the same once `_`/`-` and case
/// are set aside, or at most two edits away (one for short names). One of
/// the same group comes first, then any other place.
fn near(path: &str, group: Option<&str>) -> Option<String> {
    let name = path.rsplit('.').next().unwrap_or(path);
    let leaf = |k: &Key| k.place.map_or(k.name, |(_, n)| n);
    let of = |keys: Vec<&'static Key>| {
        let n = nearest(name, keys.iter().map(|k| leaf(k)))?;
        keys.iter().find(|k| leaf(k) == n).map(|k| k.path())
    };
    of(KEYS.iter().filter(|k| k.place.map(|(g, _)| g) == group).collect())
        .or_else(|| group.is_none().then(|| nearest(name, GROUPS.iter().map(|g| g.name)).map(str::to_string)).flatten())
        .or_else(|| of(KEYS.iter().collect()))
}

/// The one of `known` that `name` is most likely a misspelling of.
pub fn nearest<'a>(name: &str, known: impl Iterator<Item = &'a str> + Clone) -> Option<&'a str> {
    let plain = |s: &str| s.to_lowercase().replace(['-', '_', ' '], "");
    let p = plain(name);
    if let Some(k) = known.clone().find(|k| plain(k) == p) {
        return Some(k);
    }
    let most = if name.chars().count() <= 4 { 1 } else { 2 };
    known
        .map(|k| (edits(&p, &plain(k)), k))
        .filter(|(d, _)| *d <= most)
        .min_by_key(|(d, _)| *d)
        .map(|(_, n)| n)
}

/// Levenshtein distance.
#[expect(clippy::indexing_slicing, reason = "the row is made one longer than `b`, and every index is at most its length")]
fn edits(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 40 {
        format!("{}...", s.chars().take(40).collect::<String>())
    } else {
        s
    }
}

/// "0.1.0" -> "0.1", "0.1.2" -> "0.1.2": what to write in `engine:`.
fn short_version(v: &str) -> String {
    v.strip_suffix(".0").filter(|s| s.matches('.').count() == 1).unwrap_or(v).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn warn(v: Value) -> Vec<String> {
        check_against(&v, "0.3.0")
    }

    #[test]
    fn a_plain_config_is_fine() {
        assert!(warn(json!(null)).is_empty());
        // This engine's own release line, so no key is newer than the game says.
        let line = crate::version::VERSION.rsplit_once('.').unwrap().0;
        assert!(warn(json!({})).is_empty());
        let all = json!({"title": "T", "about": "A test.", "width": 640, "height": 480, "tick-rate": 0, "wake": ["mouse-move"],
            "background": "#101018", "fonts": ["outfit"], "scale": "fit", "engine": line, "default-locale": "en", "requires": ["physics"],
            "plugins": {"trail": {"length": 3}}, "assets": {"override": {"pack://ui/blue": "my-blue"}}, "buses": {"voice": {"parent": "sound"}}, "secrets": "passkey",
            "window": {"zoom": 1.5, "icon": "icon", "resizable": true, "fullscreen": false, "transparent": true, "decorations": false,
                       "always-on-top": true, "click-through": false, "moves": true, "floating": false},
            "graphics": {"filter": "linear", "hdr": true, "vfx-quality": 0.5},
            "online": {"relay": "wss://x", "netcode": "rollback", "rollback-window": 8, "seats": "open", "max-players": 6},
            "http": {"hosts": "a.example.com", "servers": {"hall": "http://localhost:8787"}},
            "package": {"id": "example.dev/t", "version": "1.0.0", "app-id": "dev.example.t", "shared": ["items"]},
            "run": {"memory-limit": 512, "history": 120, "take": true, "performance-record": true}});
        assert_eq!(warn(all.clone()), Vec::<String>::new());
        assert_eq!(moved(&all), None);
        // Every key in the table is in that config, and in the flat one.
        let one = flat(&all);
        for k in KEYS {
            assert!(k.get(&all).is_some(), "{} missing from the test config", k.path());
            assert_eq!(one.get(k.name), k.get(&all), "{}", k.path());
        }
        assert_eq!(one.as_object().unwrap().len(), KEYS.len());
        assert!(warn(json!({"background": [0.1, 0.2, 0.3]})).is_empty());
        assert!(warn(json!({"http": {"hosts": ["a", "b"]}})).is_empty());
        assert!(warn(json!({"window": {"icon": null}, "graphics": null})).is_empty());
    }

    #[test]
    fn unknown_keys_and_near_names() {
        assert_eq!(warn(json!({"tick_rate": 30})), vec!["unknown key \"tick_rate\": did you mean \"tick-rate\"?"]);
        assert_eq!(warn(json!({"tickrate": 30})), vec!["unknown key \"tickrate\": did you mean \"tick-rate\"?"]);
        assert_eq!(warn(json!({"Title": "x"})), vec!["unknown key \"Title\": did you mean \"title\"?"]);
        assert_eq!(warn(json!({"widht": 3})), vec!["unknown key \"widht\": did you mean \"width\"?"]);
        assert_eq!(warn(json!({"fullscren": true})), vec!["unknown key \"fullscren\": did you mean \"window.fullscreen\"?"]);
        let e = warn(json!({"netcode2": "rollback"}));
        assert_eq!(e, vec!["unknown key \"netcode2\": did you mean \"online.netcode\"?"]);
        let e = warn(json!({"lockstep": true}));
        assert_eq!(e, vec!["unknown key \"lockstep\": this engine ignores it (a newer engine may know it)"]);
        // Short names need a closer match: "zom" is zoom, "foo" is nothing.
        assert_eq!(warn(json!({"zom": 2})), vec!["unknown key \"zom\": did you mean \"window.zoom\"?"]);
        // In a group: a key beside it first, then one anywhere.
        assert_eq!(warn(json!({"window": {"zom": 2}})), vec!["unknown key \"window.zom\": did you mean \"window.zoom\"?"]);
        assert_eq!(warn(json!({"window": {"title": "x"}})), vec!["unknown key \"window.title\": did you mean \"title\"?"]);
        assert_eq!(warn(json!({"windw": {}})), vec!["unknown key \"windw\": did you mean \"window\"?"]);
        assert_eq!(warn(json!({"run": {"xyzzy": 1}})), vec!["unknown key \"run.xyzzy\": this engine ignores it (a newer engine may know it)"]);
        assert_eq!(warn(json!({"window": 3})), vec!["config(): window is a group of settings, not 3: ignored"]);
        assert!(warn(json!({"foo": 1}))[0].contains("ignores it"));
    }

    #[test]
    fn wrong_types() {
        let msgs = |v: Value| warn(v);
        assert_eq!(msgs(json!({"width": "640"})), vec!["config(): width: invalid type: text \"640\", expected a whole number: using the default"]);
        assert_eq!(msgs(json!({"window": {"zoom": "2"}})), vec!["config(): window.zoom: a number or auto: using the default"]);
        assert!(warn(json!({"window": {"zoom": "auto"}})).is_empty());
        assert!(warn(json!({"window": {"zoom": 1.5}})).is_empty());
        assert!(warn(json!({"width": -5}))[0].contains("width: invalid value: integer `-5`, expected a whole number"));
        assert!(warn(json!({"width": 1.5}))[0].contains("expected a whole number"));
        assert!(warn(json!({"window": {"fullscreen": "yes"}}))[0].contains("expected a boolean"));
        assert!(warn(json!({"fonts": "outfit"}))[0].contains("expected a list, like [a, b]"));
        assert!(warn(json!({"fonts": ["outfit", {"name": "mono", "fallback": ["huninn"]}, {"name": "x"}]})).is_empty());
        let e = warn(json!({"fonts": [{"name": "mono", "fallbak": ["huninn"]}]}));
        assert_eq!(e, vec!["config(): fonts[0]: a name, or a map like {name: mono, fallback: [huninn]}: using the default"]);
        assert!(warn(json!({"fonts": [{"fallback": ["huninn"]}]}))[0].contains("a name, or a map"));
        assert_eq!(warn(json!({"http": {"hosts": [1]}})), vec!["config(): http.hosts: a name or a list of names: using the default"]);
        assert!(warn(json!({"http": {"hosts": "a.example.com"}})).is_empty());
        assert_eq!(warn(json!({"background": {"r": 1}})), vec!["config(): background: a colour like '#101018', or a list of numbers: using the default"]);
        assert!(warn(json!({"http": {"servers": 3}}))[0].starts_with("config(): http.servers: invalid type: integer `3`, expected a map"));
        assert!(warn(json!({"wake": "mouse-move"}))[0].contains("expected a list, like [a, b]"));
        assert!(warn(json!({"wake": ["resize", 1]}))[0].starts_with("config(): wake[1]: invalid type: integer `1`, expected text"));
        // One wrong key doesn't hide another, and null is unset.
        assert_eq!(warn(json!({"width": "x", "height": true, "window": {"icon": null}})).len(), 2);
        assert_eq!(warn(json!([1, 2])), vec!["config() should return a map of settings, not [1,2]"]);
    }

    /// Every key in the table is a field of `GameFile`: a value that fits no
    /// type is reported for each.
    #[test]
    fn every_key_is_read() {
        for k in KEYS {
            let bad = json!({ k.name: [[]] });
            let w = read_game(&bad).1;
            assert_eq!(w.len(), 1, "{} isn't a GameFile field: {w:?}", k.name);
            assert!(w[0].starts_with(&format!("config(): {}", k.name)), "{w:?}");
        }
    }

    #[test]
    fn keys_newer_than_engine() {
        const T: Type = Type::Text;
        static ROWS: [Key; 6] = [
            within("g", key("d", T, "0.1.0", "d")),
            within("g", key("f", T, "0.3.0", "f")),
            key("engine", T, "0.1.0", "e"),
            key("a", T, "0.1.0", "a"),
            key("b", T, "0.2.0", "b"),
            Key { needs_engine: true, ..key("c", T, "0.2.1", "c") },
        ];
        static GROUP: [Key; 1] = [Key { needs_engine: true, ..key("g", Type::Map, "0.2.0", "g") }];
        let run = |v: Value| check_with(&v, "0.3.0", &ROWS, &GROUP);
        assert!(run(json!({"a": "", "b": ""})).is_empty());
        assert_eq!(
            run(json!({"engine": "0.1", "a": "", "b": ""})),
            vec!["b arrived in GAY Engine 0.2.0, but engine: says 0.1: set engine: \"0.2\" so older engines refuse the game instead of ignoring b"]
        );
        assert!(run(json!({"engine": "0.2", "b": ""})).is_empty());
        assert_eq!(
            run(json!({"c": ""})),
            vec!["c needs GAY Engine 0.2.1: add engine: \"0.2.1\" so older engines refuse the game instead of ignoring c"]
        );
        assert!(run(json!({"engine": "0.2", "c": ""}))[0].contains("set engine: \"0.2.1\""));
        assert!(run(json!({"engine": "0.2.1", "c": ""})).is_empty());
        // A key from after this engine's own release (a build between releases) says nothing.
        assert!(check_with(&json!({"engine": "0.1", "b": ""}), "0.1.5", &ROWS, &GROUP).is_empty());
        // A group needs the engine that has groups, and says so once; a key
        // newer than its group says so itself.
        assert_eq!(
            run(json!({"g": {"d": ""}})),
            vec!["g needs GAY Engine 0.2.0: add engine: \"0.2\" so older engines refuse the game instead of ignoring g"]
        );
        assert!(run(json!({"engine": "0.2", "g": {"d": ""}})).is_empty());
        let w = run(json!({"engine": "0.2", "g": {"d": "", "f": ""}}));
        assert!(w.len() == 1 && w[0].starts_with("g.f arrived in GAY Engine 0.3.0"), "{w:?}");
        // The real table: every released key is in 0.1.0, so engine "0.1" is fine.
        assert!(warn(json!({"engine": "0.1", "title": "x", "width": 3})).is_empty());
        assert_eq!(short_version("0.2.0"), "0.2");
        assert_eq!(short_version("0.2.1"), "0.2.1");
        assert_eq!(short_version("1.0.0"), "1.0");
    }

    #[test]
    fn start_only_keys_keep_their_first_value() {
        let first = json!({"online": {"relay": "wss://a"}, "title": "x"});
        let mut new = json!({"online": {"relay": "wss://b"}, "title": "y", "window": {"zoom": 2, "icon": "i"}});
        let w = keep_start_only(&first, &mut new);
        assert_eq!(new, json!({"online": {"relay": "wss://a"}, "title": "y", "window": {"icon": "i"}}));
        assert_eq!(w, vec!["window.zoom changed: it takes effect when the game restarts", "online.relay changed: it takes effect when the game restarts"]);
        // A group that went comes back with its start-only keys.
        let mut gone = json!({"title": "y"});
        assert_eq!(keep_start_only(&first, &mut gone).len(), 1);
        assert_eq!(gone, json!({"online": {"relay": "wss://a"}, "title": "y"}));
        let mut same = first.clone();
        assert!(keep_start_only(&first, &mut same).is_empty());
    }

    #[test]
    fn table_is_sane() {
        let mut names: Vec<&str> = KEYS.iter().map(|k| k.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), KEYS.len(), "a key is listed twice");
        for (g, _) in KEYS.iter().filter_map(|k| k.place) {
            assert!(is_group(g), "{g} isn't in GROUPS");
        }
        for k in KEYS.iter().chain(GROUPS) {
            assert!(k.since == UNRELEASED || crate::version::parse(k.since).is_some(), "{}: since {}", k.name, k.since);
            assert!(!k.doc.is_empty(), "{} has no doc", k.name);
        }
    }

    /// cargo xtask release finds each unreleased row by a one-line pattern
    /// (`key("<name>", Type::<X>, UNRELEASED`), so keep every row on one line.
    #[test]
    fn unreleased_rows_match_release_script() {
        let src = include_str!("config_keys.rs");
        for k in KEYS.iter().chain(GROUPS).filter(|k| k.since == UNRELEASED) {
            let row = format!("key(\"{}\", Type::{:?}, UNRELEASED", k.name, k.ty);
            assert!(src.contains(&row), "{}: cargo xtask release won't find `{row}`", k.name);
        }
    }

    /// docs/game-api.md's config block lists every key, and nothing else.
    #[test]
    fn readme_lists_every_key() {
        let readme = std::fs::read_to_string(concat!(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."), "/docs/game-api.md")).unwrap();
        let start = readme.find("## `config()` (optional)").expect("docs/game-api.md config section");
        let block = &readme[start..];
        let block = &block[block.find("```yaml").unwrap()..];
        let block = &block[..block[7..].find("```").unwrap() + 7];
        let mut listed: Vec<String> = Vec::new();
        let mut group = "";
        for l in block.lines().filter(|l| l.starts_with("  ") && !l.trim_start().starts_with('#')) {
            let name = l.trim().split(':').next().unwrap();
            if l.starts_with("    ") {
                listed.push(format!("{group}.{name}"));
            } else {
                group = name;
                listed.push(name.to_string());
            }
        }
        let known: Vec<String> = KEYS.iter().chain(GROUPS).map(Key::path).collect();
        for k in &known {
            assert!(listed.contains(k), "docs/game-api.md's config block doesn't list {k}");
        }
        for n in &listed {
            assert!(known.contains(n), "docs/game-api.md's config block lists {n}, which config_keys.rs doesn't know");
        }
    }

    /// The names from before the groups: an error that says what to write.
    #[test]
    fn moved_keys_say_where() {
        assert_eq!(moved(&json!({"zoom": 2, "title": "T"})).unwrap(), "zoom moved: write window: {zoom: 2} (docs/game-api.md, config)");
        let all = moved(&json!({"zoom": "auto", "icon": "my-icon", "http": ["a.dev", "localhost:8787"], "version": "1.0", "window-moves": true, "servers": {"a": null}}));
        let all = all.unwrap();
        for part in ["window: {zoom: auto, icon: my-icon, moves: true}", "http: {hosts: [a.dev, \"localhost:8787\"], servers: {..}}", "package: {version: \"1.0\"}"] {
            assert!(all.contains(part), "{part}: {all}");
        }
        assert!(moved(&json!({"http": "a.dev"})).unwrap().contains("write http: {hosts: a.dev}"));
        assert_eq!(moved(&json!({"http": {"hosts": ["a.dev"]}})), None);
        assert_eq!(moved(&json!({"http": null})), None);
        assert_eq!(moved(&json!(null)), None);
        // Both at once: the old place is the error, whatever the group says.
        assert!(moved(&json!({"zoom": 2, "window": {"zoom": 3}})).is_some());
    }

    /// The browser reads only keys in the table (until web-unify moves its
    /// reader into Rust).
    #[test]
    fn web_reads_only_known_keys() {
        let js = std::fs::read_to_string(concat!(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."), "/web/engine.js")).unwrap();
        let mut seen = Vec::new();
        for (i, _) in js.match_indices("config") {
            let rest = &js[i + "config".len()..];
            let rest = rest.strip_prefix('?').unwrap_or(rest);
            let name = if let Some(r) = rest.strip_prefix('.') {
                r.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next().unwrap_or("")
            } else if let Some(r) = rest.strip_prefix("['") {
                r.split('\'').next().unwrap_or("")
            } else {
                continue;
            };
            if !name.is_empty() {
                seen.push(name.to_string());
            }
        }
        assert!(seen.iter().any(|n| n == "title"), "found no config reads in web/engine.js: {seen:?}");
        for n in seen {
            assert!(find(&n).is_some(), "web/engine.js reads config.{n}, which config_keys.rs doesn't list");
        }
    }

    #[test]
    fn edit_distance() {
        assert_eq!(edits("kitten", "sitting"), 3);
        assert_eq!(edits("", "abc"), 3);
        assert_eq!(edits("abc", "abc"), 0);
    }
}
