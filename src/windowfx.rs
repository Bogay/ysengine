//! The mouse cursor (`cursor` effect) and the window icon (`config: icon`).
//!
//! Both are output only: nothing a game sees changes, so replays are
//! unaffected. A cursor is a system shape, `none` (hidden over the window) or
//! an `assets/` PNG with a hot spot; the window icon is an `assets/` PNG.
//! winit makes image cursors only with the event loop at hand, so
//! [`Cursors::set`] notes an image it has not made yet and [`Cursors::flush`]
//! makes it when the loop next comes round.

use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use winit::event_loop::ActiveEventLoop;
use winit::window::{CursorIcon, CustomCursor, Icon, Window};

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
}

/// Read a `cursor` effect's value.
pub fn parse_cursor(v: &Value) -> Result<Cursor, String> {
    let bad = || format!("unknown cursor {v} (use none, {SHAPES}, or {{\"image\" name \"hot\" [x y]}})");
    match v {
        Value::String(s) if s == "none" => Ok(Cursor::Hidden),
        Value::String(s) => crate::input::cursor_icon(s).map(Cursor::Shape).ok_or_else(bad),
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
    let path = assets.join(format!("{name}.png"));
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .to_rgba8();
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
}

impl Cursors {
    pub fn new(assets: PathBuf) -> Cursors {
        Cursors { assets, made: HashMap::new(), pending: None }
    }

    /// Show the cursor `c` asks for (an image not made yet, at the next [`flush`](Self::flush)).
    pub fn set(&mut self, w: &Window, c: Cursor) {
        self.pending = None;
        match c {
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
}
