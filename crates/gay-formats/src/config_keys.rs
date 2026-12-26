//! Every key a game's `config()` may return: its type, the release it
//! arrived in, whether it may change on a hot reload, and what it does.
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
//! config block (a test checks both ways). The browser's reader is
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

/// A config() as written, each key as the type the table says. Every key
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

/// Read a config() map as a [`GameFile`], with a message for each key whose
/// value doesn't fit (that key is left out: the game uses its default).
pub fn read_game(v: &Value) -> (GameFile, Vec<String>) {
    crate::serde_read::read_each("config()", "", v)
}

/// One config key.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub name: &'static str,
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
    Key { name, ty, since, start_only: false, needs_engine: false, doc }
}

const fn start_only(k: Key) -> Key {
    Key { start_only: true, ..k }
}

/// Every key, in docs/game-api.md's order.
pub const KEYS: &[Key] = &[
    key("title", Type::Text, "0.1.0", "the window title; online, players of the same title meet"),
    key("about", Type::Text, "0.4.0", "a sentence or two on the game, for game lists (the browser studio's)"),
    key("id", Type::Text, "0.5.0", "<domain>/<name>, such as bogay.dev/farm: the game's full name, which signs its game package; app-id is made from it"),
    key("version", Type::Text, "0.5.0", "the game's own version, such as 1.2.0, for game packages"),
    key("app-id", Type::Text, "0.5.0", "a reverse-DNS name like dev.example.farm: the system's name for the game, which its notifications come from"),
    key("width", Type::Whole, "0.1.0", "logical canvas width (800)"),
    key("height", Type::Whole, "0.1.0", "logical canvas height (600)"),
    key("tick-rate", Type::Whole, "0.1.0", "updates per second (60); 0 is turn-based"),
    key("wake", Type::Names, "0.1.0", "what else wakes a turn-based game: mouse-move, resize"),
    key("background", Type::Color, "0.1.0", "the clear colour"),
    key("fonts", Type::Fonts, "0.1.0", "TTF fonts the browser loads, and each one's fallback fonts"),
    key("scale", Type::Text, "0.1.0", "fit, integer or stretch"),
    key("filter", Type::Text, "0.2.0", "nearest or linear sprite sampling"),
    key("hdr", Type::Bool, "0.4.0", "draw in 16-bit float colour: colours past white are kept for bloom and post: tonemap"),
    key("resizable", Type::Bool, "0.1.0", "the logical size follows the window"),
    key("fullscreen", Type::Bool, "0.1.0", "start in borderless fullscreen"),
    start_only(key("zoom", Type::NumberOrAuto, "0.1.0", "the window starts at width x height times this; auto: the biggest whole zoom that fits the screen")),
    key("icon", Type::Text, "0.2.0", "assets/<name>.png is the window icon"),
    start_only(key("transparent", Type::Bool, "0.4.0", "the window is see-through where the frame is: give background an alpha below 1")),
    key("decorations", Type::Bool, "0.4.0", "false: the window has no title bar or border"),
    key("always-on-top", Type::Bool, "0.4.0", "the window stays above other windows"),
    key("click-through", Type::Bool, "0.4.0", "clicks go through the window to what is under it"),
    start_only(key("window-moves", Type::Bool, "0.4.0", "the game reads and moves its windows on the desktop (input.windows); Linux runs it through X11")),
    start_only(key("take", Type::Bool, "0.7.0", "a desktop run keeps its inputs since the start, for the take effect (docs/takes.md)")),
    start_only(key("relay", Type::Text, "0.1.0", "start in this relay's lobby")),
    start_only(key("netcode", Type::Text, "0.2.0", "online: lockstep (default) or rollback (ysc)")),
    start_only(key("rollback-window", Type::Whole, "0.2.0", "ticks a rollback game may run on guessed inputs (8)")),
    start_only(key("seats", Type::Text, "0.3.0", "online: fixed (default) or open (players join and leave while it plays)")),
    start_only(key("max-players", Type::Whole, "0.3.0", "with seats: open, the most players a room takes (8)")),
    key("http", Type::NameOrNames, "0.2.0", "hosts the http effect may reach"),
    key("shared", Type::Names, "0.7.0", "the shared-state keys a hosted world asks its hub to write: gay bundle --sign signs them into its release statement's wants (docs/plugins/world-update.md)"),
    key("servers", Type::Map, "0.4.0", "the game's servers by name, each an address (env.servers); --server or ?server.NAME= points one elsewhere, and http may reach them"),
    key("buses", Type::Map, "0.6.0", "audio buses by name, each with a parent, volume, effects and duck (docs/prelude/sound.md, Buses)"),
    key("secrets", Type::Text, "0.3.0", "passkey: the browser unlocks the secret effect's secrets with a passkey (WebAuthn PRF)"),
    key("engine", Type::Text, "0.1.0", "the GAY Engine version the game was made for"),
    key("memory-limit", Type::Whole, "0.2.0", "MB the game may use (ysc)"),
    key("default-locale", Type::Text, "0.2.0", "the language of lang/*.yaml every key has"),
    key("vfx-quality", Type::Number, "0.2.0", "the share of cosmetic particles drawn, 0 to 1"),
    key("history", Type::Whole, "0.2.0", "states `run` keeps for time travel, 0 for none (600)"),
    key("performance-record", Type::Bool, "0.7.0", "the game may read engine://performance.json, how it ran on this machine"),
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

/// What is wrong with a config map, one message each, worded for the game's
/// author. `engine` is this engine's version (for the `since` check).
pub fn check(v: &Value) -> Vec<String> {
    check_against(v, crate::version::VERSION)
}

fn check_against(v: &Value, have: &str) -> Vec<String> {
    check_with(v, have, KEYS)
}

fn check_with(v: &Value, have: &str, keys: &'static [Key]) -> Vec<String> {
    let map = match v {
        Value::Null => return Vec::new(),
        Value::Object(m) => m,
        other => return vec![format!("config() should return a map of settings, not {}", short(other))],
    };
    let game_engine = v.get("engine").and_then(Value::as_str).and_then(crate::version::parse);
    let have = crate::version::parse(have);
    let mut out: Vec<String> = read_game(v).1.into_iter().map(|m| format!("{m}: using the default")).collect();
    for (name, _) in map {
        let Some(k) = keys.iter().find(|k| k.name == name) else {
            out.push(match near(name) {
                Some(n) => format!("unknown key {name:?}: did you mean {n:?}?"),
                None => format!("unknown key {name:?}: this engine ignores it (a newer engine may know it)"),
            });
            continue;
        };
        let Some(since) = crate::version::parse(k.since) else { continue };
        // A key this engine has but its own release predates can't happen,
        // except in a build between releases; say nothing then.
        if have.is_some_and(|h| since > h) {
            continue;
        }
        match game_engine {
            Some(e) if e < since => out.push(format!(
                "{name} arrived in GAY Engine {}, but engine: says {}: set engine: \"{}\" so older engines refuse the game instead of ignoring {name}",
                k.since,
                v["engine"].as_str().unwrap_or_default(),
                short_version(k.since)
            )),
            None if k.needs_engine => out.push(format!(
                "{name} needs GAY Engine {}: add engine: \"{}\" so older engines refuse the game instead of ignoring {name}",
                k.since,
                short_version(k.since)
            )),
            _ => {}
        }
    }
    out
}

/// The start-only keys whose value differs between the config the game
/// started with and a reloaded one: put the first value back in `new` and
/// say so.
pub fn keep_start_only(first: &Value, new: &mut Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(m) = new.as_object_mut() else { return out };
    for k in KEYS.iter().filter(|k| k.start_only) {
        let was = first.get(k.name).cloned().unwrap_or(Value::Null);
        let now = m.get(k.name).cloned().unwrap_or(Value::Null);
        if was != now {
            out.push(format!("{} changed: it takes effect when the game restarts", k.name));
            if was.is_null() {
                m.remove(k.name);
            } else {
                m.insert(k.name.to_string(), was);
            }
        }
    }
    out
}

/// A known key close to `name`: the same once `_`/`-` and case are set
/// aside, or at most two edits away (one for short names).
fn near(name: &str) -> Option<&'static str> {
    nearest(name, KEYS.iter().map(|k| k.name))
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
        let mut all = json!({"title": "T", "about": "A test.", "app-id": "dev.example.t", "width": 640, "height": 480, "tick-rate": 0, "wake": ["mouse-move"],
            "background": "#101018", "fonts": ["outfit"], "scale": "fit", "filter": "linear", "hdr": true, "resizable": true,
            "fullscreen": false, "zoom": 1.5, "icon": "icon", "transparent": true, "decorations": false, "always-on-top": true, "click-through": false, "window-moves": true, "relay": "wss://x", "netcode": "rollback", "rollback-window": 8, "seats": "open", "max-players": 6, "http": "a.example.com", "shared": ["items"], "servers": {"hall": "http://localhost:8787"}, "secrets": "passkey",
            "engine": line, "memory-limit": 512, "default-locale": "en", "vfx-quality": 0.5, "history": 120, "requires": ["physics"], "plugins": {"trail": {"length": 3}},
            "assets": {"override": {"pack://ui/blue": "my-blue"}}});
        // (More than json! takes in one map.)
        all["id"] = json!("example.dev/t");
        all["version"] = json!("1.0.0");
        all["performance-record"] = json!(true);
        all["take"] = json!(true);
        all["buses"] = json!({"voice": {"parent": "sound"}});
        assert_eq!(warn(all.clone()), Vec::<String>::new());
        // Every key in the table is in that config.
        for k in KEYS {
            assert!(all.get(k.name).is_some(), "{} missing from the test config", k.name);
        }
        assert!(warn(json!({"background": [0.1, 0.2, 0.3]})).is_empty());
        assert!(warn(json!({"http": ["a", "b"]})).is_empty());
        assert!(warn(json!({"icon": null})).is_empty());
    }

    #[test]
    fn unknown_keys_and_near_names() {
        assert_eq!(warn(json!({"tick_rate": 30})), vec!["unknown key \"tick_rate\": did you mean \"tick-rate\"?"]);
        assert_eq!(warn(json!({"tickrate": 30})), vec!["unknown key \"tickrate\": did you mean \"tick-rate\"?"]);
        assert_eq!(warn(json!({"Title": "x"})), vec!["unknown key \"Title\": did you mean \"title\"?"]);
        assert_eq!(warn(json!({"widht": 3})), vec!["unknown key \"widht\": did you mean \"width\"?"]);
        assert_eq!(warn(json!({"fullscren": true})), vec!["unknown key \"fullscren\": did you mean \"fullscreen\"?"]);
        let e = warn(json!({"netcode2": "rollback"}));
        assert_eq!(e, vec!["unknown key \"netcode2\": did you mean \"netcode\"?"]);
        let e = warn(json!({"lockstep": true}));
        assert_eq!(e, vec!["unknown key \"lockstep\": this engine ignores it (a newer engine may know it)"]);
        // Short names need a closer match: "zom" is zoom, "foo" is nothing.
        assert_eq!(warn(json!({"zom": 2})), vec!["unknown key \"zom\": did you mean \"zoom\"?"]);
        assert!(warn(json!({"foo": 1}))[0].contains("ignores it"));
    }

    #[test]
    fn wrong_types() {
        let msgs = |v: Value| warn(v);
        assert_eq!(msgs(json!({"width": "640"})), vec!["config(): width: invalid type: text \"640\", expected a whole number: using the default"]);
        assert_eq!(msgs(json!({"zoom": "2"})), vec!["config(): zoom: a number or auto: using the default"]);
        assert!(warn(json!({"zoom": "auto"})).is_empty());
        assert!(warn(json!({"zoom": 1.5})).is_empty());
        assert!(warn(json!({"width": -5}))[0].contains("width: invalid value: integer `-5`, expected a whole number"));
        assert!(warn(json!({"width": 1.5}))[0].contains("expected a whole number"));
        assert!(warn(json!({"fullscreen": "yes"}))[0].contains("expected a boolean"));
        assert!(warn(json!({"fonts": "outfit"}))[0].contains("expected a list, like [a, b]"));
        assert!(warn(json!({"fonts": ["outfit", {"name": "mono", "fallback": ["huninn"]}, {"name": "x"}]})).is_empty());
        let e = warn(json!({"fonts": [{"name": "mono", "fallbak": ["huninn"]}]}));
        assert_eq!(e, vec!["config(): fonts[0]: a name, or a map like {name: mono, fallback: [huninn]}: using the default"]);
        assert!(warn(json!({"fonts": [{"fallback": ["huninn"]}]}))[0].contains("a name, or a map"));
        assert_eq!(warn(json!({"http": [1]})), vec!["config(): http: a name or a list of names: using the default"]);
        assert!(warn(json!({"http": "a.example.com"})).is_empty());
        assert_eq!(warn(json!({"background": {"r": 1}})), vec!["config(): background: a colour like '#101018', or a list of numbers: using the default"]);
        assert!(warn(json!({"servers": 3}))[0].starts_with("config(): servers: invalid type: integer `3`, expected a map"));
        assert!(warn(json!({"wake": "mouse-move"}))[0].contains("expected a list, like [a, b]"));
        assert!(warn(json!({"wake": ["resize", 1]}))[0].starts_with("config(): wake[1]: invalid type: integer `1`, expected text"));
        // One wrong key doesn't hide another, and null is unset.
        assert_eq!(warn(json!({"width": "x", "height": true, "icon": null})).len(), 2);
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
        static ROWS: [Key; 4] = [
            key("engine", T, "0.1.0", "e"),
            key("a", T, "0.1.0", "a"),
            key("b", T, "0.2.0", "b"),
            Key { needs_engine: true, ..key("c", T, "0.2.1", "c") },
        ];
        let run = |v: Value| check_with(&v, "0.3.0", &ROWS);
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
        assert!(check_with(&json!({"engine": "0.1", "b": ""}), "0.1.5", &ROWS).is_empty());
        // The real table: every released key is in 0.1.0, so engine "0.1" is fine.
        assert!(warn(json!({"engine": "0.1", "title": "x", "relay": "wss://r"})).is_empty());
        assert_eq!(short_version("0.2.0"), "0.2");
        assert_eq!(short_version("0.2.1"), "0.2.1");
        assert_eq!(short_version("1.0.0"), "1.0");
    }

    #[test]
    fn start_only_keys_keep_their_first_value() {
        let first = json!({"relay": "wss://a", "title": "x"});
        let mut new = json!({"relay": "wss://b", "title": "y", "zoom": 2});
        let w = keep_start_only(&first, &mut new);
        assert_eq!(new, json!({"relay": "wss://a", "title": "y"}));
        assert_eq!(w, vec!["zoom changed: it takes effect when the game restarts", "relay changed: it takes effect when the game restarts"]);
        let mut same = first.clone();
        assert!(keep_start_only(&first, &mut same).is_empty());
    }

    #[test]
    fn table_is_sane() {
        let mut names: Vec<&str> = KEYS.iter().map(|k| k.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), KEYS.len(), "a key is listed twice");
        for k in KEYS {
            assert!(k.since == UNRELEASED || crate::version::parse(k.since).is_some(), "{}: since {}", k.name, k.since);
            assert!(!k.doc.is_empty(), "{} has no doc", k.name);
        }
    }

    /// cargo xtask release finds each unreleased row by a one-line pattern
    /// (`key("<name>", Type::<X>, UNRELEASED`), so keep every row on one line.
    #[test]
    fn unreleased_rows_match_release_script() {
        let src = include_str!("config_keys.rs");
        for k in KEYS.iter().filter(|k| k.since == UNRELEASED) {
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
        let listed: Vec<&str> = block
            .lines()
            .filter(|l| l.starts_with("  ") && !l.trim_start().starts_with('#'))
            .filter_map(|l| l.trim().split(':').next())
            .collect();
        for k in KEYS {
            assert!(listed.contains(&k.name), "docs/game-api.md's config block doesn't list {}", k.name);
        }
        for n in &listed {
            assert!(find(n).is_some(), "docs/game-api.md's config block lists {n}, which config_keys.rs doesn't know");
        }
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
