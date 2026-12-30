//! What an effect asks for. An effect is a map named by one of its keys
//! (docs/game-api.md, "update"), and [`read`] says which. The window
//! (crates/gay/src/app/effects.rs) and the browser's page
//! (web/engine/src/shell.rs) both match on [`Effect`] with no arm for "the
//! rest", so a new one that either of them leaves out doesn't compile.

use gay_formats::audio_rules::{is_bus_effect, is_one_shot, is_volume_effect};
use serde_json::Value;
use std::borrow::Cow;

macro_rules! effects {
    ($($kind:ident $name:literal,)*) => {
        /// The effects by name. An effect with two of the names is the first of
        /// them here.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum Effect { $($kind,)* }

        impl Effect {
            pub const ALL: &[Effect] = &[$(Effect::$kind,)*];

            /// The key that names it.
            pub fn name(self) -> &'static str {
                match self { $(Effect::$kind => $name,)* }
            }

            fn named(name: &str) -> Option<Effect> {
                match name { $($name => Some(Effect::$kind),)* _ => None }
            }
        }
    };
}

effects! {
    // The core carries these out itself (crates/gay-core/src/game/tick.rs), so they
    // come first: it has done one of them whatever else the map says.
    Pick "pick",
    Fs "fs",
    Load "load",
    Http "http",
    Secret "secret",
    Save "save",
    // The prelude's own saves.
    KeptSave "_save",
    TickRate "tick-rate",
    Locale "locale",
    Physics "physics",
    // On the page these come back from the core.
    Source "source",
    Video "video",
    Notify "notify",
    Game "game",
    ToHost "to-host",
    PackForget "pack-forget",
    Sound "sound",
    SoundMake "sound-make",
    SoundStop "sound-stop",
    Music "music",
    Bus "bus",
    Volume "volume",
    Listener "listener",
    Log "log",
    MeshMake "mesh-make",
    MeshFree "mesh-free",
    ImageMake "image-make",
    ImageDrop "image-drop",
    FontFallback "font-fallback",
    Title "title",
    WindowDrag "window-drag",
    Fullscreen "fullscreen",
    Copy "copy",
    Open "open",
    ScreenKeyboard "screen-keyboard",
    Cursor "cursor",
    Rumble "rumble",
    Lobby "lobby",
    AskClose "ask-close",
    Ime "ime",
    ContentScale "content-scale",
    Take "take",
    UpdateAgain "update-again",
    WakeIn "wake-in",
    Window "window",
    WindowClose "window-close",
    // The scene editor's answer to a command (docs/editor.md).
    CmdReply "cmd-reply",
    // It lets an agent send it commands (`gay mcp --edit --window`, docs/mcp.md), or no longer.
    CmdListen "cmd-listen",
    Quit "quit",
}

/// What rollback does with an effect of an update it may run more than once
/// (a guessed one, then again with the real inputs): docs/multiplayer.md, "Rollback".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxClass {
    /// Part of the simulation: applied on every run and rolled back with the
    /// frame (`Game::advance` does it).
    State,
    /// Carried out the first time the update runs, never again when it runs
    /// again, never taken back.
    OneShot,
    /// Carried out on every run, so the last run wins, as when a player who
    /// comes back catches up.
    Voice,
    /// Must not happen on a guess: carried out once every machine has
    /// confirmed the update, from its last run. A mesh made on a guess would
    /// stay drawn when the real run makes none, since a game makes a mesh
    /// only when it changes. Effects nobody knows are here too, so that they
    /// are named once.
    Commit,
    /// Off in online games: every machine runs every player's update, so one
    /// player's click would open the page on everyone's.
    Offline,
}

impl Effect {
    /// Which effect `e` is, if it is one.
    pub fn of(e: &Value) -> Option<Effect> {
        e.as_object()?.keys().filter_map(|k| Effect::named(k)).filter(|k| k.fits(e)).min()
    }

    /// Whether `e`, which has this name among its keys, is this effect: the
    /// name may be another effect's option, or its value nothing it can use.
    fn fits(self, e: &Value) -> bool {
        let v = &e[self.name()];
        match self {
            Effect::Fs | Effect::Http | Effect::Notify | Effect::Physics | Effect::Sound | Effect::Title => v.is_string(),
            Effect::Pick => e.get("sound").is_none(),
            // As the core has it (gay_core::game::is_locale_effect).
            Effect::Locale => e.as_object().is_some_and(|m| m.len() == 1) && (v.is_string() || v.is_null()),
            Effect::Source => v.is_string() || v.is_null() && e.get("close").is_some(),
            Effect::Bus => is_bus_effect(e),
            Effect::Volume => is_volume_effect(e),
            _ => true,
        }
    }

    /// The effect names that are options of this one, or None when its
    /// options may have any name.
    fn options(self) -> Option<&'static [&'static str]> {
        Some(match self {
            Effect::Fs | Effect::Http | Effect::Physics | Effect::Source | Effect::Game | Effect::Lobby => return None,
            Effect::Sound => &["pick", "volume", "bus"],
            Effect::Music => &["volume", "bus"],
            Effect::Video => &["volume", "bus", "sound"],
            Effect::Bus => &["volume"],
            Effect::Notify => &["title"],
            // The clock takes both from one map ([`crate::clock::asked`]).
            Effect::UpdateAgain => &["wake-in"],
            _ => &[],
        })
    }

    /// How rollback treats `e`, which is this effect.
    fn class(self, e: &Value) -> FxClass {
        match self {
            Effect::Physics | Effect::TickRate | Effect::Locale | Effect::Video => FxClass::State,
            Effect::Fs | Effect::Game | Effect::Pick | Effect::Load | Effect::Open | Effect::UpdateAgain | Effect::WakeIn | Effect::Secret | Effect::Notify | Effect::Source => FxClass::Offline,
            Effect::Rumble | Effect::Log => FxClass::OneShot,
            Effect::Sound if is_one_shot(e) => FxClass::OneShot,
            Effect::Sound | Effect::SoundMake | Effect::SoundStop | Effect::Music | Effect::Bus | Effect::Volume | Effect::Listener => FxClass::Voice,
            Effect::Http
            | Effect::Save
            | Effect::KeptSave
            | Effect::ToHost
            | Effect::PackForget
            | Effect::MeshMake
            | Effect::MeshFree
            | Effect::ImageMake
            | Effect::ImageDrop
            | Effect::FontFallback
            | Effect::Title
            | Effect::WindowDrag
            | Effect::Fullscreen
            | Effect::Copy
            | Effect::ScreenKeyboard
            | Effect::Cursor
            | Effect::Lobby
            | Effect::AskClose
            | Effect::Ime
            | Effect::ContentScale
            | Effect::Take
            | Effect::Window
            | Effect::WindowClose
            | Effect::CmdReply
            | Effect::CmdListen
            | Effect::Quit => FxClass::Commit,
        }
    }
}

/// Which effect `e` is, or None when nothing can be done with it, and what
/// is wrong with it, for the game's author. The words name keys only: the
/// values may be the player's, and the log goes into bug reports.
pub fn read(e: &Value) -> (Option<Effect>, Option<String>) {
    let Some(effect) = Effect::of(e) else {
        let keys = e.as_object().map(|m| m.keys().map(String::as_str).collect::<Vec<_>>().join(" "));
        return (None, Some(format!("unknown effect: {}", keys.unwrap_or_default())));
    };
    let bad = match effect {
        Effect::ContentScale => content_scale(&e["content-scale"]).err(),
        Effect::ImageDrop if !e["image-drop"].is_string() => Some(format!("image-drop wants a name, not {}", e["image-drop"])),
        _ => None,
    };
    if bad.is_some() {
        return (None, bad);
    }
    (Some(effect), left_out(effect, e))
}

/// A message when `e` names another effect beside `effect`, which isn't done.
fn left_out(effect: Effect, e: &Value) -> Option<String> {
    let options = effect.options()?;
    let others: Vec<&str> = e.as_object()?.keys().map(String::as_str).filter(|k| Effect::named(k).is_some_and(|x| x != effect) && !options.contains(k)).collect();
    (!others.is_empty()).then(|| format!("one effect does one thing: this one did {}, not {}. Return a map for each", effect.name(), others.join(" or ")))
}

/// How rollback treats `e`.
pub fn fx_class(e: &Value) -> FxClass {
    Effect::of(e).map_or(FxClass::Commit, |x| x.class(e))
}

/// Split one run's effects into those to carry out now and those that wait
/// for the update to settle. `one_shots`: this run may play one-shot sounds
/// and rumbles.
pub fn sort(fx: Vec<Value>, one_shots: bool) -> (Vec<Value>, Vec<Value>) {
    let mut now = Vec::new();
    let mut later = Vec::new();
    for e in fx {
        match fx_class(&e) {
            FxClass::State | FxClass::Offline => {}
            FxClass::OneShot if one_shots => now.push(e),
            FxClass::OneShot => {}
            FxClass::Voice => now.push(e),
            FxClass::Commit => later.push(e),
        }
    }
    (now, later)
}

/// The value of the last effect of this kind among `fx`: what a game that
/// asks twice in an update means.
pub fn last(fx: &[Value], effect: Effect) -> Option<&Value> {
    fx.iter().rev().find(|e| Effect::of(e) == Some(effect)).map(|e| &e[effect.name()])
}

/// `log`'s and `copy`'s text: anything that isn't text as JSON.
pub fn text(v: &Value) -> Cow<'_, str> {
    v.as_str().map_or_else(|| v.to_string().into(), Cow::from)
}

/// The `content-scale` effect's zoom: a number from 0.5 to 4 (1 is the
/// display's own size).
pub fn content_scale(v: &Value) -> Result<f64, String> {
    match v.as_f64() {
        Some(k) if (0.5..=4.0).contains(&k) => Ok(k),
        _ => Err(format!("content-scale wants a number from 0.5 to 4, not {v}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_effect_is_named_by_its_first_name() {
        for (e, want) in [
            (json!({"title": "x"}), Some(Effect::Title)),
            (json!({"copy": "a", "title": "b"}), Some(Effect::Title)),
            (json!({"sound": "hit", "volume": 0.5, "bus": "world", "pick": ["a"]}), Some(Effect::Sound)),
            (json!({"music": "theme", "bus": "score"}), Some(Effect::Music)),
            (json!({"bus": "world", "volume": 0.5}), Some(Effect::Bus)),
            (json!({"video": "t", "file": "t.webm", "sound": false}), Some(Effect::Video)),
            (json!({"notify": "show", "title": "Farm"}), Some(Effect::Notify)),
            (json!({"fs": "write", "path": "user://a.wav", "sound": {"secs": 1}}), Some(Effect::Fs)),
            (json!({"source": null, "close": "id"}), Some(Effect::Source)),
            (json!({"source": null}), None),
            (json!({"sound": null, "volume": 1}), None),
            (json!({"soudn": "hit"}), None),
            (json!("sound"), None),
        ] {
            assert_eq!(Effect::of(&e), want, "{e}");
        }
    }

    #[test]
    fn what_is_wrong_names_keys_and_no_values() {
        for (e, effect, said) in [
            (json!({"soudn": "a-secret"}), None, Some("unknown effect: soudn")),
            (json!({"fs": 5}), None, Some("unknown effect: fs")),
            (json!({"copy": "a-secret", "title": "b"}), Some(Effect::Title), Some("one effect does one thing: this one did title, not copy. Return a map for each")),
            (json!({"image-drop": 7}), None, Some("image-drop wants a name, not 7")),
            (json!({"content-scale": 9}), None, Some("content-scale wants a number from 0.5 to 4, not 9")),
            // Names that are options.
            (json!({"sound": "hit", "volume": 0.5}), Some(Effect::Sound), None),
            (json!({"game": "open", "title": "x"}), Some(Effect::Game), None),
            (json!({"wake-in": 1, "update-again": true}), Some(Effect::UpdateAgain), None),
        ] {
            assert_eq!(read(&e), (effect, said.map(String::from)), "{e}");
        }
    }

    #[test]
    fn content_scale_has_a_range() {
        assert_eq!(content_scale(&json!(1.5)), Ok(1.5));
        assert_eq!(content_scale(&json!(2)), Ok(2.0));
        for bad in [json!(0.25), json!(5), json!("big")] {
            assert!(content_scale(&bad).is_err());
        }
    }

    #[test]
    fn the_last_of_a_kind_counts() {
        let fx = [json!({"ime": false}), json!({"ime": {"x": 1}}), json!({"title": "t"})];
        assert_eq!(last(&fx, Effect::Ime), Some(&json!({"x": 1})));
        assert_eq!(last(&fx, Effect::AskClose), None);
    }

    /// Every effect has a place in rollback (docs/multiplayer.md); the
    /// interesting ones are the ones whose options decide.
    #[test]
    fn every_effect_has_a_rollback_class() {
        use FxClass::*;
        let cases = [
            (json!({"physics": "add", "id": 1}), State),
            (json!({"tick-rate": 30}), State),
            (json!({"locale": "fr"}), State),
            (json!({"locale": null}), State),
            (json!({"video": "intro", "seek": 2}), State),
            (json!({"sound": "hit"}), OneShot),
            (json!({"sound": "hit", "volume": 0.5}), OneShot),
            (json!({"rumble": 0, "strong": 1, "ms": 100}), OneShot),
            (json!({"log": "hi"}), OneShot),
            (json!({"sound": "engine", "id": "car"}), Voice),
            (json!({"sound": "wind", "loop": true}), Voice),
            (json!({"sound-stop": "car"}), Voice),
            (json!({"sound-make": "blip", "samples": [0]}), Voice),
            (json!({"music": "theme"}), Voice),
            (json!({"volume": {"music": 0.5}}), Voice),
            (json!({"save": "slot1", "data": {}}), Commit),
            (json!({"_save": "_x", "data": {}}), Commit),
            (json!({"lobby": "leave"}), Commit),
            (json!({"http": "post", "url": "https://x", "from": 0}), Commit),
            (json!({"mesh-make": "m", "positions": [0, 0, 0]}), Commit),
            (json!({"mesh-free": "m"}), Commit),
            (json!({"copy": "text"}), Commit),
            (json!({"ask-close": true}), Commit),
            (json!({"content-scale": 2}), Commit),
            (json!({"font-fallback": "ja"}), Commit),
            (json!({"title": "t"}), Commit),
            (json!({"fullscreen": true}), Commit),
            (json!({"cursor": "none"}), Commit),
            (json!({"ime": false}), Commit),
            (json!({"screen-keyboard": true}), Commit),
            (json!({"quit": true}), Commit),
            (json!({"something-new": 1}), Commit),
            (json!({"fs": "read", "path": "a"}), Offline),
            (json!({"game": "start", "id": "g"}), Offline),
            (json!({"pick": [1, 2], "id": "p"}), Offline),
            (json!({"load": "world"}), Offline),
            (json!({"open": "https://example.com"}), Offline),
            (json!({"update-again": true}), Offline),
            (json!({"wake-in": 1}), Offline),
            (json!({"sound": "engine", "id": 7}), Voice),
            (json!({"sound": "hit", "id": null}), OneShot),
            (json!({"sound": "hit", "loop": "yes"}), OneShot),
            (json!({"source": "sysstat", "call": "sample", "id": "cpu"}), Offline),
        ];
        for (e, want) in cases {
            assert_eq!(fx_class(&e), want, "{e}");
        }
    }

    #[test]
    fn sorting_follows_the_classes() {
        let fx = vec![
            json!({"sound": "hit"}),
            json!({"sound": "engine", "id": "car", "loop": true}),
            json!({"save": {"slot": "a", "data": 1}}),
            json!({"lobby": "leave"}),
            json!({"http": "post", "url": "https://x", "from": 0}),
            json!({"tick-rate": 30}),
        ];
        let (now, later) = sort(fx.clone(), true);
        assert!(now.contains(&json!({"sound": "hit"})), "{now:?}");
        assert!(now.iter().any(|e| e.get("id").is_some()), "a voice plays: {now:?}");
        assert_eq!(
            later,
            vec![json!({"save": {"slot": "a", "data": 1}}), json!({"lobby": "leave"}), json!({"http": "post", "url": "https://x", "from": 0})]
        );
        let (again, _) = sort(fx, false);
        assert!(!again.contains(&json!({"sound": "hit"})), "a re-run plays no one-shot: {again:?}");
        assert!(again.iter().any(|e| e.get("id").is_some()), "but voices follow it: {again:?}");
    }
}
