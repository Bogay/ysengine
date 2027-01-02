//! How the game's window looks (`config: transparent`, `decorations`,
//! `always-on-top`, `click-through`), read from the config. Kept apart from
//! crates/gay-desktop/src/windowfx.rs (which needs winit) so the browser's core can read it too.

use serde_json::Value;

/// How the game's window looks, from its config. `transparent` is read
/// when the window opens; the rest follow a hot reload too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Looks {
    /// The window is see-through where the frame is clear: the surface
    /// takes premultiplied alpha and the letterbox is cleared, not black.
    pub transparent: bool,
    /// A title bar and border (`decorations: false` takes them off).
    pub decorations: bool,
    pub always_on_top: bool,
    /// Clicks go through the window to whatever is under it.
    pub click_through: bool,
}

impl Default for Looks {
    fn default() -> Self {
        Looks { transparent: false, decorations: true, always_on_top: false, click_through: false }
    }
}

impl Looks {
    pub fn of(config: &Value) -> Looks {
        let flag = |k: &str, d: bool| config.get(k).and_then(Value::as_bool).unwrap_or(d);
        let floating = flag("floating", false);
        Looks {
            transparent: flag("transparent", false),
            decorations: flag("decorations", true) && !floating,
            always_on_top: flag("always-on-top", false) || floating,
            click_through: flag("click-through", false),
        }
    }
}
