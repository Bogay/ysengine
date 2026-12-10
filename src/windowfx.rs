//! The mouse cursor (`cursor` effect), the window icon (`config: icon`) and
//! how the window looks (`config: transparent`, `decorations`,
//! `always-on-top`, `click-through`; [`Looks`]).
//!
//! A cursor is a system shape, `none` (hidden over the window), an
//! `assets/` PNG with a hot spot, or `lock`: hidden and held in the window,
//! with the game reading the motion as input.mouse.dx / dy. The window icon
//! is an `assets/` PNG. Only `lock` changes what the game sees (whether it
//! took hold is input.mouse.locked, recorded like the rest of the input).
//! winit makes image cursors only with the event loop at hand, so
//! [`Cursors::set`] notes an image it has not made yet and [`Cursors::flush`]
//! makes it when the loop next comes round.

use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use winit::event_loop::ActiveEventLoop;
use winit::window::{CursorGrabMode, CursorIcon, CustomCursor, Icon, Window};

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
        Looks {
            transparent: flag("transparent", false),
            decorations: flag("decorations", true),
            always_on_top: flag("always-on-top", false),
            click_through: flag("click-through", false),
        }
    }

    /// The level a window with these looks sits at.
    pub fn level(&self) -> winit::window::WindowLevel {
        if self.always_on_top { winit::window::WindowLevel::AlwaysOnTop } else { winit::window::WindowLevel::Normal }
    }

    /// Bring an open window in line with `self` (all but `transparent`,
    /// which only a new window can change). `was` is what it has now.
    pub fn apply(&self, was: &Looks, w: &Window) {
        if self.decorations != was.decorations {
            w.set_decorations(self.decorations);
        }
        if self.always_on_top != was.always_on_top {
            w.set_window_level(self.level());
        }
        if self.click_through != was.click_through {
            if let Err(e) = w.set_cursor_hittest(!self.click_through) {
                eprintln!("click-through: this platform can't pass clicks through a window ({e})");
            }
        }
    }
}

/// The system cursor shapes, for messages.
pub const SHAPES: &str = "default pointer text move grab grabbing crosshair ew-resize ns-resize not-allowed";

/// What a `cursor` effect asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Cursor {
    Shape(CursorIcon),
    /// `none`: no cursor over the window.
    Hidden,
    /// `{"image" name "hot" [x y]}`: assets/<name>.png, its hot spot `hot`
    /// pixels from its top left.
    Image { name: String, hot: (u16, u16) },
    /// `lock`: hidden, and held so it can't leave the window.
    Lock,
}

/// Read an `ime` effect's value: the text caret's `x y w h` in canvas
/// pixels (the candidate window goes by it) to allow the IME there, or
/// `None` for `false` / `null` (no text widget has the focus).
pub fn parse_ime(v: &Value) -> Result<Option<[f64; 4]>, String> {
    let n = |k: &str| v.get(k).and_then(Value::as_f64).filter(|n| n.is_finite());
    match v {
        Value::Bool(false) | Value::Null => Ok(None),
        Value::Object(_) => match (n("x"), n("y"), n("w"), n("h")) {
            (Some(x), Some(y), Some(w), Some(h)) => Ok(Some([x, y, w, h])),
            _ => Err(format!("ime {v} needs numbers x, y, w and h")),
        },
        _ => Err(format!("unknown ime {v} (use {{\"x\" 0 \"y\" 0 \"w\" 2 \"h\" 12}} or false)")),
    }
}

/// Read a `cursor` effect's value.
pub fn parse_cursor(v: &Value) -> Result<Cursor, String> {
    let bad = || format!("unknown cursor {v} (use none, lock, {SHAPES}, or {{\"image\" name \"hot\" [x y]}})");
    match v {
        Value::String(s) if s == "none" => Ok(Cursor::Hidden),
        Value::String(s) if s == "lock" => Ok(Cursor::Lock),
        Value::String(s) => crate::keys::cursor_icon(s).map(Cursor::Shape).ok_or_else(bad),
        Value::Object(m) => {
            let name = m.get("image").and_then(Value::as_str).filter(|n| !n.is_empty()).ok_or_else(bad)?;
            let coord = |c: &Value| c.as_f64().filter(|n| *n >= 0.0 && *n < 65536.0).map(|n| n as u16);
            let hot = match m.get("hot") {
                None | Some(Value::Null) => (0, 0),
                Some(Value::Array(a)) if a.len() == 2 => match (coord(&a[0]), coord(&a[1])) {
                    (Some(x), Some(y)) => (x, y),
                    _ => return Err(bad()),
                },
                Some(_) => return Err(bad()),
            };
            Ok(Cursor::Image { name: name.to_string(), hot })
        }
        _ => Err(bad()),
    }
}

/// assets/<name>.png as RGBA pixels, width and height.
pub fn load_png(assets: &Path, name: &str) -> Result<(Vec<u8>, u32, u32), String> {
    let path = crate::packs::asset_path(assets, &format!("{name}.png"))?;
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let img = crate::load::load::<crate::load_media::Png>(&bytes).map_err(|e| format!("{}: {e}", path.display()))?.0;
    let (w, h) = img.dimensions();
    Ok((img.into_raw(), w, h))
}

/// The window icon `config: icon` names, saying why when there is none.
pub fn window_icon(assets: &Path, name: &str) -> Option<Icon> {
    let made = load_png(assets, name).and_then(|(rgba, w, h)| Icon::from_rgba(rgba, w, h).map_err(|e| e.to_string()));
    made.map_err(|e| eprintln!("config icon: {e}")).ok()
}

/// The cursor over the game's window, and the image cursors made so far.
pub struct Cursors {
    assets: PathBuf,
    /// Image cursors by name and hot spot; None for one that failed (said so once).
    made: HashMap<(String, u16, u16), Option<CustomCursor>>,
    /// An image cursor asked for and not made yet.
    pending: Option<(String, u16, u16)>,
    /// The game asked for `lock` (and nothing since).
    want_lock: bool,
    /// The pointer is held now (not while the window is in the background).
    grabbed: bool,
    /// Holding the pointer failed once already (said so).
    grab_failed: bool,
}

impl Cursors {
    pub fn new(assets: PathBuf) -> Cursors {
        Cursors { assets, made: HashMap::new(), pending: None, want_lock: false, grabbed: false, grab_failed: false }
    }

    /// Whether the pointer is locked now (input.mouse.locked).
    pub fn locked(&self) -> bool {
        self.grabbed
    }

    /// Hold the pointer in the window: locked where the platform can
    /// (Wayland, macOS, Windows), else confined to the window (X11).
    fn grab(&mut self, w: &Window) {
        let r = w.set_cursor_grab(CursorGrabMode::Locked).or_else(|_| w.set_cursor_grab(CursorGrabMode::Confined));
        self.grabbed = r.is_ok();
        if let Err(e) = r
            && !self.grab_failed {
            self.grab_failed = true;
            eprintln!("cursor lock: {e}");
        }
    }

    fn release(&mut self, w: &Window) {
        if self.grabbed {
            let _ = w.set_cursor_grab(CursorGrabMode::None);
        }
        self.grabbed = false;
    }

    /// The window gained or lost focus: a locked pointer is let go while
    /// another window has the focus, and held again when it comes back.
    pub fn focus(&mut self, w: &Window, focused: bool) {
        if !self.want_lock {
            return;
        }
        if focused {
            self.grab(w);
        } else {
            self.release(w);
        }
    }

    /// Show the cursor `c` asks for (an image not made yet, at the next [`flush`](Self::flush)).
    pub fn set(&mut self, w: &Window, c: Cursor) {
        self.pending = None;
        if c != Cursor::Lock && self.want_lock {
            self.want_lock = false;
            self.release(w);
        }
        match c {
            Cursor::Lock => {
                self.want_lock = true;
                w.set_cursor_visible(false);
                if w.has_focus() {
                    self.grab(w);
                }
            }
            Cursor::Shape(icon) => {
                w.set_cursor(icon);
                w.set_cursor_visible(true);
            }
            Cursor::Hidden => w.set_cursor_visible(false),
            Cursor::Image { name, hot } => {
                let key = (name, hot.0, hot.1);
                match self.made.get(&key) {
                    Some(Some(cursor)) => {
                        w.set_cursor(cursor.clone());
                        w.set_cursor_visible(true);
                    }
                    Some(None) => {}
                    None => self.pending = Some(key),
                }
            }
        }
    }

    /// Make and show the image cursor [`set`](Self::set) asked for.
    pub fn flush(&mut self, el: &ActiveEventLoop, w: &Window) {
        let Some(key) = self.pending.take() else { return };
        let (name, hx, hy) = &key;
        let source = load_png(&self.assets, name).and_then(|(rgba, iw, ih)| {
            let (iw, ih) = (u16::try_from(iw).unwrap_or(u16::MAX), u16::try_from(ih).unwrap_or(u16::MAX));
            if *hx >= iw || *hy >= ih {
                return Err(format!("hot spot [{hx} {hy}] is outside the {iw}x{ih} image"));
            }
            CustomCursor::from_rgba(rgba, iw, ih, *hx, *hy).map_err(|e| e.to_string())
        });
        let cursor = match source {
            Ok(s) => Some(el.create_custom_cursor(s)),
            Err(e) => {
                eprintln!("cursor image {name}: {e}");
                None
            }
        };
        if let Some(c) = &cursor {
            w.set_cursor(c.clone());
            w.set_cursor_visible(true);
        }
        self.made.insert(key, cursor);
    }

    /// The assets changed (a reload): make image cursors again when next asked.
    pub fn reload(&mut self) {
        self.made.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cursor_effects() {
        assert_eq!(parse_cursor(&json!("pointer")), Ok(Cursor::Shape(CursorIcon::Pointer)));
        assert_eq!(parse_cursor(&json!("none")), Ok(Cursor::Hidden));
        assert_eq!(parse_cursor(&json!("lock")), Ok(Cursor::Lock));
        assert_eq!(parse_cursor(&json!({"image": "hand", "hot": [4, 2]})), Ok(Cursor::Image { name: "hand".into(), hot: (4, 2) }));
        assert_eq!(parse_cursor(&json!({"image": "hand"})), Ok(Cursor::Image { name: "hand".into(), hot: (0, 0) }));
        for bad in [json!("hand"), json!(3), json!({"image": ""}), json!({"image": "hand", "hot": [-1, 0]}), json!({"image": "hand", "hot": 4})] {
            assert!(parse_cursor(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn icons_and_cursor_images_load_from_assets() {
        let dir = std::env::temp_dir().join(format!("gay-windowfx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbaImage::from_pixel(3, 2, image::Rgba([255, 0, 0, 255])).save(dir.join("dot.png")).unwrap();
        let (rgba, w, h) = load_png(&dir, "dot").unwrap();
        assert_eq!((rgba.len(), w, h), (24, 3, 2));
        assert!(window_icon(&dir, "dot").is_some());
        assert!(window_icon(&dir, "missing").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ime_effect_values() {
        use serde_json::json;
        assert_eq!(parse_ime(&json!(false)), Ok(None));
        assert_eq!(parse_ime(&json!({"x": 1, "y": 2.5, "w": 2, "h": 12})), Ok(Some([1.0, 2.5, 2.0, 12.0])));
        assert!(parse_ime(&json!({"x": 1})).is_err() && parse_ime(&json!("on")).is_err());
    }
}
