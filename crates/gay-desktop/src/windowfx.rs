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
use winit::cursor::{CursorIcon, CustomCursor, CustomCursorSource};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::icon::{Icon, RgbaIcon};
use winit::window::{CursorGrabMode, ImeCapabilities, ImeEnableRequest, ImeHint, ImePurpose, ImeRequest, ImeRequestData, Window, WindowAttributes};

pub use crate::window_looks::Looks;

/// What [`Looks`] (the core's) mean for a winit window.
pub trait WindowLooks {
    fn level(&self) -> winit::window::WindowLevel;
    fn apply(&self, was: &Looks, w: &dyn Window);
}

impl WindowLooks for Looks {
    /// The level a window with these looks sits at.
    fn level(&self) -> winit::window::WindowLevel {
        if self.always_on_top { winit::window::WindowLevel::AlwaysOnTop } else { winit::window::WindowLevel::Normal }
    }

    /// Bring an open window in line with `self` (all but `transparent`,
    /// which only a new window can change). `was` is what it has now.
    fn apply(&self, was: &Looks, w: &dyn Window) {
        if self.decorations != was.decorations {
            w.set_decorations(self.decorations);
        }
        if self.always_on_top != was.always_on_top {
            w.set_window_level(self.level());
        }
        if self.click_through != was.click_through
            && let Err(e) = w.set_cursor_hittest(!self.click_through)
        {
            gay_formats::note!("click-through: this platform can't pass clicks through a window ({e})");
        }
    }
}

/// The attributes every window of a game starts from. A notch of the mouse
/// wheel is one line on every platform: Windows would count its own lines per
/// notch (3) as well.
pub fn attributes() -> WindowAttributes {
    let attrs = WindowAttributes::default();
    #[cfg(windows)]
    let attrs = attrs.with_platform_attributes(Box::new(
        winit::platform::windows::WindowAttributesWindows::default().with_use_system_scroll_speed(false),
    ));
    attrs
}

/// The system cursor shapes, for messages.
pub const SHAPES: &str = "default pointer text move grab grabbing crosshair ew-resize ns-resize not-allowed";

/// What a `cursor` effect asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Cursor {
    Shape(CursorIcon),
    /// `none`: no cursor over the window.
    Hidden,
    /// `{"image" name "hot" [x y]}`: `assets/<name>.png`, its hot spot `hot`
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

/// Allow the IME, with its candidate window by the caret; again to move it there.
pub fn ime_at(w: &dyn Window, pos: PhysicalPosition<f64>, size: PhysicalSize<f64>) {
    let data = ImeRequestData::default().with_cursor_area(pos.into(), size.into());
    let ask = if w.ime_capabilities().is_some() {
        Some(ImeRequest::Update(data))
    } else {
        let data = data.with_hint_and_purpose(ImeHint::NONE, ImePurpose::Normal);
        ImeEnableRequest::new(ImeCapabilities::new().with_cursor_area().with_hint_and_purpose(), data).map(ImeRequest::Enable)
    };
    // A platform without an IME says so each time; typing works without it.
    let _ = ask.map(|a| w.request_ime_update(a));
}

/// No text widget has the focus: keys go to the game, not to the IME.
pub fn ime_off(w: &dyn Window) {
    let _ = w.request_ime_update(ImeRequest::Disable);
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

/// `assets/<name>.png` as RGBA pixels, width and height.
pub fn load_png(assets: &Path, name: &str) -> Result<(Vec<u8>, u32, u32), String> {
    let path = crate::packs::asset_path(assets, &format!("{name}.png"))?;
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let img = crate::load::load::<crate::load_media::Png>(&bytes).map_err(|e| format!("{}: {e}", path.display()))?.0;
    let (w, h) = img.dimensions();
    Ok((img.into_raw(), w, h))
}

/// The window icon `config: icon` names, saying why when there is none.
pub fn window_icon(assets: &Path, name: &str) -> Option<Icon> {
    let made = load_png(assets, name).and_then(|(rgba, w, h)| RgbaIcon::new(rgba, w, h).map(Icon::from).map_err(|e| e.to_string()));
    made.map_err(|e| gay_formats::note!("config icon: {e}")).ok()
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
    fn grab(&mut self, w: &dyn Window) {
        let r = w.set_cursor_grab(CursorGrabMode::Locked).or_else(|_| w.set_cursor_grab(CursorGrabMode::Confined));
        self.grabbed = r.is_ok();
        if let Err(e) = r
            && !self.grab_failed {
            self.grab_failed = true;
            gay_formats::note!("cursor lock: {e}");
        }
    }

    fn release(&mut self, w: &dyn Window) {
        if self.grabbed {
            let _ = w.set_cursor_grab(CursorGrabMode::None);
        }
        self.grabbed = false;
    }

    /// The window gained or lost focus: a locked pointer is let go while
    /// another window has the focus, and held again when it comes back.
    pub fn focus(&mut self, w: &dyn Window, focused: bool) {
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
    pub fn set(&mut self, w: &dyn Window, c: Cursor) {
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
                w.set_cursor(icon.into());
                w.set_cursor_visible(true);
            }
            Cursor::Hidden => w.set_cursor_visible(false),
            Cursor::Image { name, hot } => {
                let key = (name, hot.0, hot.1);
                match self.made.get(&key) {
                    Some(Some(cursor)) => {
                        w.set_cursor(cursor.clone().into());
                        w.set_cursor_visible(true);
                    }
                    Some(None) => {}
                    None => self.pending = Some(key),
                }
            }
        }
    }

    /// Make and show the image cursor [`set`](Self::set) asked for.
    pub fn flush(&mut self, el: &dyn ActiveEventLoop, w: &dyn Window) {
        let Some(key) = self.pending.take() else { return };
        let (name, hx, hy) = &key;
        let source = load_png(&self.assets, name).and_then(|(rgba, iw, ih)| {
            let (iw, ih) = (u16::try_from(iw).unwrap_or(u16::MAX), u16::try_from(ih).unwrap_or(u16::MAX));
            if *hx >= iw || *hy >= ih {
                return Err(format!("hot spot [{hx} {hy}] is outside the {iw}x{ih} image"));
            }
            CustomCursorSource::from_rgba(rgba, iw, ih, *hx, *hy).map_err(|e| e.to_string())
        });
        let cursor = match source.and_then(|s| el.create_custom_cursor(s).map_err(|e| e.to_string())) {
            Ok(c) => Some(c),
            Err(e) => {
                gay_formats::note!("cursor image {name}: {e}");
                None
            }
        };
        if let Some(c) = &cursor {
            w.set_cursor(c.clone().into());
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
        let dir = gay_test_tmp::dir().join(format!("gay-windowfx-{}", std::process::id()));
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
