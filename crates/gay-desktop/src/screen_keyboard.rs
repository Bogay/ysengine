//! The `screen-keyboard` effect: open (true) or close (false) the system's
//! on-screen keyboard. `ui-text-field` and `ui-text-area` send it when tapped
//! or pressed with pad-a, and false when they lose the focus.
//!
//! Only Steam's keyboard is wired up, without Steamworks: under Steam's
//! gamepad UI (Steam Deck Game Mode, or Big Picture with the Deck UI) the
//! engine hands `steam://open/keyboard` / `steam://close/keyboard` to the
//! system's opener, which passes them to the running Steam client. Those
//! addresses are not in Valve's docs; other engines use them on the Deck.
//! Elsewhere the effect does nothing: a desktop has a keyboard, and the
//! browser's hidden IME text box already brings up a phone's keyboard.
//!
//! `GAY_ENGINE_SCREEN_KEYBOARD=steam` forces the Steam keyboard on (to try it
//! in desktop Big Picture), `off` turns it off.

use serde_json::Value;

/// Which on-screen keyboard to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    None,
    Steam,
}

/// The keyboard for this environment; `env` reads a variable.
pub fn detect(env: impl Fn(&str) -> Option<String>) -> Kind {
    let is = |k: &str, v: &str| env(k).is_some_and(|s| s.eq_ignore_ascii_case(v));
    match env("GAY_ENGINE_SCREEN_KEYBOARD").as_deref().map(str::to_ascii_lowercase).as_deref() {
        Some("steam") => return Kind::Steam,
        Some("off") => return Kind::None,
        _ => {}
    }
    // Steam sets SteamGamepadUI=1 for games started from its gamepad UI; Game
    // Mode runs under gamescope. In Desktop Mode (SteamDeck=1 is set there
    // too) the keyboard would open behind a fullscreen game, so not there.
    let gamepad_ui = is("SteamGamepadUI", "1") || (is("XDG_CURRENT_DESKTOP", "gamescope") && (is("SteamDeck", "1") || is("SteamOS", "1")));
    if cfg!(target_os = "linux") && gamepad_ui {
        Kind::Steam
    } else {
        Kind::None
    }
}

/// Read a `screen-keyboard` effect's value: true opens, false closes.
pub fn parse(v: &Value) -> Result<bool, String> {
    v.as_bool().ok_or_else(|| format!("screen-keyboard wants true or false, not {v}"))
}

/// The address that opens or closes the keyboard, if this kind has one.
pub fn address(kind: Kind, open: bool) -> Option<&'static str> {
    match (kind, open) {
        (Kind::Steam, true) => Some("steam://open/keyboard"),
        (Kind::Steam, false) => Some("steam://close/keyboard"),
        (Kind::None, _) => None,
    }
}

/// Apply a `screen-keyboard` effect (a live window only).
pub fn apply(v: &Value) {
    static KIND: std::sync::OnceLock<Kind> = std::sync::OnceLock::new();
    let open = match parse(v) {
        Ok(b) => b,
        Err(m) => return gay_formats::note!("{m}"),
    };
    let kind = *KIND.get_or_init(|| detect(|k| std::env::var(k).ok()));
    if let Some(url) = address(kind, open) {
        println!("[screen-keyboard] {url}");
        if let Err(e) = crate::opener::spawn(url) {
            gay_formats::note!("[screen-keyboard] no system opener ({e}): {url}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }

    #[test]
    fn steam_keyboard_only_under_the_gamepad_ui() {
        let steam = if cfg!(target_os = "linux") { Kind::Steam } else { Kind::None };
        assert_eq!(detect(env(&[])), Kind::None);
        assert_eq!(detect(env(&[("SteamGamepadUI", "1")])), steam);
        assert_eq!(detect(env(&[("SteamDeck", "1"), ("XDG_CURRENT_DESKTOP", "gamescope")])), steam);
        assert_eq!(detect(env(&[("SteamOS", "1"), ("XDG_CURRENT_DESKTOP", "gamescope")])), steam);
        // Desktop Mode on a Deck: the keyboard would open behind the game.
        assert_eq!(detect(env(&[("SteamDeck", "1"), ("XDG_CURRENT_DESKTOP", "KDE")])), Kind::None);
        assert_eq!(detect(env(&[("SteamAppId", "480")])), Kind::None);
        assert_eq!(detect(env(&[("GAY_ENGINE_SCREEN_KEYBOARD", "steam")])), Kind::Steam);
        assert_eq!(detect(env(&[("GAY_ENGINE_SCREEN_KEYBOARD", "Off"), ("SteamGamepadUI", "1")])), Kind::None);
    }

    #[test]
    fn effect_values_and_addresses() {
        assert_eq!(parse(&json!(true)), Ok(true));
        assert_eq!(parse(&json!(false)), Ok(false));
        assert!(parse(&json!("open")).unwrap_err().contains("true or false"));
        assert_eq!(address(Kind::Steam, true), Some("steam://open/keyboard"));
        assert_eq!(address(Kind::Steam, false), Some("steam://close/keyboard"));
        assert_eq!(address(Kind::None, true), None);
    }
}
