//! What the player did since the last update, as the JSON `input` map that
//! `update(state input)` receives. Everything a game can see comes through
//! here, and `--record` writes exactly this map, so replays and `shot` see
//! the same mouse buttons, wheel, gamepads and typed text as the live run.
//!
//! Mouse buttons, gamepad buttons and the wheel also appear as key names in
//! `keys` / `pressed` / `released` (`mouse-right`, `pad-a`, `wheel-up`), so
//! the action bindings in `30-input.ys` can bind them like any key.
//!
//! Touches are `input.touches` (see `Touch`); the first finger down also
//! moves the mouse and holds `mouse-left`, so mouse UIs work on a touch screen.
//!
//! The window (crates/gay/src/app/events.rs) and the browser's page (web/engine/src/input.rs)
//! hand their events to the same [`Input`], so the rules are the same on both.

mod later;

use gay_formats::audio_buses::Level;
use later::{Event, Later};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;
use gay_ys_host::gay_ys::{map::Map as YscMap, value::Value as YscValue};

/// A stick past this far in one direction holds `pad-lstick-left` and friends.
const STICK_KEY_AT: f32 = 0.5;

/// Presses of the same mouse button this close together (in time, and in
/// logical pixels) count as a double or triple click. winit can't ask the OS
/// for its double-click time, so this is the browser build's value too.
pub const CLICK_TIME: Duration = Duration::from_millis(500);
pub const CLICK_SLOP: f32 = 4.0;

/// Gamepad axes, in the order of `Pad::axes`.
pub const AXES: [&str; 6] = ["lx", "ly", "rx", "ry", "lt", "rt"];

/// Pre-interned `gay_ys::Value::Str` keys so per-tick input construction and
/// JSON conversion reuse `Rc<str>` handles instead of allocating every tick.
pub struct YscKeyCache {
    pub dt: YscValue,
    pub tick: YscValue,
    pub keys: YscValue,
    pub pressed: YscValue,
    pub released: YscValue,
    pub repeated: YscValue,
    pub mouse: YscValue,
    pub text: YscValue,
    pub pads: YscValue,
    pub touches: YscValue,
    pub screen: YscValue,
    pub paste: YscValue,
    pub woke: YscValue,
    pub music: YscValue,
    pub physics: YscValue,
    pub videos: YscValue,
    pub view: YscValue,
    pub fx: YscValue,
    x: YscValue,
    y: YscValue,
    down: YscValue,
    wheel: YscValue,
    wheel_x: YscValue,
    clicks: YscValue,
    dx: YscValue,
    dy: YscValue,
    locked: YscValue,
    id: YscValue,
    name: YscValue,
    buttons: YscValue,
    axes: YscValue,
    axes_names: [YscValue; 6],
    width: YscValue,
    height: YscValue,
    empty_str: YscValue,
    empty_map: YscValue,
    empty_vec: YscValue,
    dynamic: HashMap<String, YscValue>,
}

impl Default for YscKeyCache {
    fn default() -> Self {
        Self {
            dt: YscValue::str("dt"),
            tick: YscValue::str("tick"),
            keys: YscValue::str("keys"),
            pressed: YscValue::str("pressed"),
            released: YscValue::str("released"),
            repeated: YscValue::str("repeated"),
            mouse: YscValue::str("mouse"),
            text: YscValue::str("text"),
            pads: YscValue::str("pads"),
            touches: YscValue::str("touches"),
            screen: YscValue::str("screen"),
            paste: YscValue::str("paste"),
            woke: YscValue::str("woke"),
            music: YscValue::str("music"),
            physics: YscValue::str("physics"),
            videos: YscValue::str("videos"),
            view: YscValue::str("view"),
            fx: YscValue::str("fx"),
            x: YscValue::str("x"),
            y: YscValue::str("y"),
            down: YscValue::str("down"),
            wheel: YscValue::str("wheel"),
            wheel_x: YscValue::str("wheel-x"),
            clicks: YscValue::str("clicks"),
            dx: YscValue::str("dx"),
            dy: YscValue::str("dy"),
            locked: YscValue::str("locked"),
            id: YscValue::str("id"),
            name: YscValue::str("name"),
            buttons: YscValue::str("buttons"),
            axes: YscValue::str("axes"),
            axes_names: AXES.map(YscValue::str),
            width: YscValue::str("width"),
            height: YscValue::str("height"),
            empty_str: YscValue::str(""),
            empty_map: YscValue::map(YscMap::default()),
            empty_vec: YscValue::vec(Default::default()),
            dynamic: HashMap::new(),
        }
    }
}

impl YscKeyCache {
    pub fn intern(&mut self, s: &str) -> YscValue {
        if s.is_empty() {
            return self.empty_str.clone();
        }
        if let Some(v) = self.dynamic.get(s) {
            return v.clone();
        }
        let v = YscValue::str(s);
        if self.dynamic.len() < 4096 {
            self.dynamic.insert(s.to_string(), v.clone());
        }
        v
    }
}

pub fn from_json_interned(j: &Value, keys: &mut YscKeyCache) -> YscValue {
    match j {
        Value::Null => YscValue::Nil,
        Value::Bool(b) => YscValue::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                YscValue::Int(i)
            } else {
                YscValue::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => {
            if s.is_empty() {
                keys.empty_str.clone()
            } else {
                YscValue::str(s)
            }
        }
        Value::Array(a) => {
            if a.is_empty() {
                keys.empty_vec.clone()
            } else {
                YscValue::vec(a.iter().map(|v| from_json_interned(v, keys)).collect())
            }
        }
        Value::Object(o) => {
            if o.is_empty() {
                keys.empty_map.clone()
            } else if let Some(pairs) = ordered_pairs(o) {
                // A map that keeps its file's key order (`fs` read
                // `"ordered" true`, crates/gay-formats/src/load.rs ordered_map).
                let mut m = YscMap::default();
                for kv in pairs.chunks(2) {
                    m.insert(from_json_interned(&kv[0], keys), from_json_interned(&kv[1], keys));
                }
                YscValue::map(m)
            } else {
                YscValue::map(from_json_object_interned(o, keys))
            }
        }
    }
}

/// The key-value pairs of an ordered map (`{ORDERED [k v ...]}`), as
/// gay_ys::value::from_json reads it too.
fn ordered_pairs(o: &Map<String, Value>) -> Option<&[Value]> {
    if o.len() != 1 {
        return None;
    }
    o.get(crate::load::ORDERED)?.as_array().filter(|p| p.len() % 2 == 0).map(Vec::as_slice)
}

pub fn from_json_object_interned(o: &Map<String, Value>, keys: &mut YscKeyCache) -> YscMap {
    // JSON object keys are distinct.
    YscMap::from_distinct(o.iter().map(|(k, v)| (keys.intern(k), from_json_interned(v, keys))).collect())
}

fn key_map<S: AsRef<str>>(set: &BTreeSet<S>, keys: &mut YscKeyCache) -> YscValue {
    if set.is_empty() {
        return keys.empty_map.clone();
    }
    YscValue::map(YscMap::from_distinct(
        set.iter().map(|k| (keys.intern(k.as_ref()), YscValue::Bool(true))).collect(),
    ))
}

/// One connected gamepad.
#[derive(Default, Clone)]
pub struct Pad {
    pub name: String,
    /// Buttons held now (`a`, `start`, `up`, ...; see `gamepad.rs`).
    pub held: BTreeSet<&'static str>,
    pub pressed: BTreeSet<&'static str>,
    pub released: BTreeSet<&'static str>,
    /// When each of `pressed` went down.
    pub press_times: BTreeMap<&'static str, Duration>,
    /// lx ly rx ry in -1..1 (y down), lt rt in 0..1.
    pub axes: [f32; 6],
}

impl Pad {
    /// Stick directions held, as key names: `lstick-left` ... `rstick-down`.
    fn stick_keys(&self) -> impl Iterator<Item = &'static str> + '_ {
        const NAMES: [[&str; 4]; 2] = [
            ["lstick-left", "lstick-right", "lstick-up", "lstick-down"],
            ["rstick-left", "rstick-right", "rstick-up", "rstick-down"],
        ];
        (0..2).flat_map(move |s| {
            let (x, y) = (self.axes[2 * s], self.axes[2 * s + 1]);
            let on = [x <= -STICK_KEY_AT, x >= STICK_KEY_AT, y <= -STICK_KEY_AT, y >= STICK_KEY_AT];
            (0..4).filter(move |&i| on[i]).map(move |i| NAMES[s][i])
        })
    }

    pub fn press(&mut self, b: &'static str, now: Duration) {
        if self.held.insert(b) {
            self.pressed.insert(b);
            self.press_times.insert(b, now);
        }
    }

    pub fn release(&mut self, b: &'static str) {
        if self.held.remove(b) {
            self.released.insert(b);
        }
    }

    /// Set an axis, turning stick directions that cross the threshold into
    /// presses and releases of the matching `*stick-*` keys.
    pub fn set_axis(&mut self, i: usize, v: f32, now: Duration) {
        let before: BTreeSet<_> = self.stick_keys().collect();
        self.axes[i] = v.clamp(-1.0, 1.0);
        let after: BTreeSet<_> = self.stick_keys().collect();
        for b in after.difference(&before) {
            self.pressed.insert(b);
            self.press_times.insert(b, now);
        }
        self.released.extend(before.difference(&after));
    }

    fn to_json(&self, id: usize) -> Value {
        let set = |s: &BTreeSet<&str>| Value::Object(s.iter().map(|k| (k.to_string(), Value::Bool(true))).collect());
        let mut held = self.held.clone();
        held.extend(self.stick_keys());
        // Three decimals: enough for any game, and recordings stay small.
        let axes: Map<String, Value> =
            AXES.iter().zip(self.axes).map(|(k, v)| (k.to_string(), json!((v as f64 * 1000.0).round() / 1000.0))).collect();
        json!({
            "id": id,
            "name": self.name,
            "buttons": set(&held),
            "pressed": set(&self.pressed),
            "released": set(&self.released),
            "axes": axes,
        })
    }

    fn to_ysc(&self, id: usize, keys: &mut YscKeyCache) -> YscValue {
        let mut buttons = YscMap::default();
        for b in self.held.iter().copied().chain(self.stick_keys()) {
            buttons.insert(keys.intern(b), YscValue::Bool(true));
        }
        let buttons = if buttons.is_empty() { keys.empty_map.clone() } else { YscValue::map(buttons) };
        let pressed = key_map(&self.pressed, keys);
        let released = key_map(&self.released, keys);
        let axes = YscValue::map(YscMap::from_distinct_small(
            (0..6)
                .map(|i| {
                    (
                        keys.axes_names[i].clone(),
                        YscValue::Float((self.axes[i] as f64 * 1000.0).round() / 1000.0),
                    )
                })
                .collect(),
        ));
        let id_val = i64::try_from(id).map(YscValue::Int).unwrap_or(YscValue::Float(id as f64));
        let name_val = if self.name.is_empty() { keys.empty_str.clone() } else { YscValue::str(&self.name) };
        YscValue::map(YscMap::from_distinct_small(vec![
            (keys.id.clone(), id_val),
            (keys.name.clone(), name_val),
            (keys.buttons.clone(), buttons),
            (keys.pressed.clone(), pressed),
            (keys.released.clone(), released),
            (keys.axes.clone(), axes),
        ]))
    }
}

/// One finger on the screen, in canvas coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Touch {
    pub x: f32,
    pub y: f32,
    /// It went down since the last update.
    pub pressed: bool,
    /// It came up (or the OS cancelled it) since the last update: the touch
    /// shows once more with `released`, then is gone.
    pub released: bool,
}

#[derive(Default)]
pub struct Input {
    /// Keys and mouse buttons held now, by key name.
    pub held: BTreeSet<String>,
    pub pressed: BTreeSet<String>,
    pub released: BTreeSet<String>,
    /// Keys the OS auto-repeated (held down) since the last update.
    pub repeated: BTreeSet<String>,
    pub mouse: (f32, f32),
    /// How far the mouse moved since the last update, in canvas pixels
    /// (input.mouse.dx / dy). While locked it is the raw motion; x and y stay.
    pub delta: (f32, f32),
    /// The pointer is locked (a `{"cursor" "lock"}` effect took hold).
    pub locked: bool,
    /// The last mouse position is where the pointer really is: false at
    /// first, after locking or unlocking, and once it left the window, so
    /// the next move doesn't count the jump as motion.
    mouse_known: bool,
    /// Wheel movement since the last update, in lines; +y is down, +x right.
    pub wheel: (f32, f32),
    /// When each key and mouse button in `pressed` went down.
    press_times: BTreeMap<String, Duration>,
    /// When the stretch of time the next update stands for began, on the clock of the events'
    /// times (input.press-times); None in a turn-based or online game.
    pub tick_at: Option<Duration>,
    /// Text typed since the last update.
    pub text: String,
    /// Connected gamepads by id.
    pub pads: BTreeMap<usize, Pad>,
    /// Logical canvas size from the window (resizable games only).
    pub screen: Option<(u32, u32)>,
    /// The screen size changed since the last update.
    pub resized: bool,
    /// The mouse moved since the last update (for config `wake: [mouse-move]`).
    pub moved: bool,
    /// Clipboard text pasted (Ctrl+V / Cmd+V) since the last update.
    pub paste: String,
    /// Why a turn-based game updates with nothing else happening:
    /// "again" (an `update-again` effect) or "timer" (`wake-in`), as
    /// input.woke (#477, #492).
    pub woke: Option<&'static str>,
    /// The IME's in-progress text (input.preedit): its text and the cursor
    /// or selection in it as character indexes. A level, not an edge: it
    /// stays until the IME changes it. Not shared online or by hosted games.
    pub preedit: Option<(String, Option<(usize, usize)>)>,
    /// The preedit changed since the last update (wakes a turn-based game).
    pub preedit_changed: bool,
    /// The music now (input.music), set by the host before each update.
    pub music: Option<MusicState>,
    /// How loud the metered buses are (input.audio), set as the music is.
    pub levels: Option<Levels>,
    /// input.mouse.clicks: 1, 2 or 3 when a mouse button was pressed since
    /// the last update (a single, double or triple click), else 0.
    pub clicks: u8,
    /// The last mouse press: button, when, where, and its click count.
    last_click: Option<(String, Duration, (f32, f32), u8)>,
    /// Fingers on the screen by their small id (`input.touches`).
    pub touches: BTreeMap<u32, Touch>,
    /// The OS's touch ids (winit's) to our small ones.
    touch_ids: BTreeMap<u64, u32>,
    /// The small id of the touch that drives the mouse, while it is down.
    mouse_touch: Option<u32>,
    /// A multi-window game's windows and monitors (crates/gay-desktop/src/desk.rs): the
    /// top-level keys `windows`, `monitors`, `window-moves` and, for one
    /// update, `window-closed`.
    pub desk: Option<Map<String, Value>>,
    /// A window moved, resized, took or lost the focus or closed since the
    /// last update (wakes a turn-based game).
    pub desk_changed: bool,
    /// input.mouse.window: the window the mouse is over, in a game with
    /// windows.
    pub mouse_window: Option<String>,
    /// Key and button events that wait for the next update.
    later: Later,
}

/// The music as a game sees it: `input.music` is `{"name" "pos" "playing"}`,
/// or absent when no music is set. `pos` is seconds into the track, after
/// its loop; `playing` is false while the track waits (autoplay, a muted
/// engine) or has not made a sound yet.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct MusicState {
    pub name: String,
    pub pos: f64,
    pub playing: bool,
}

/// The levels of the metered buses by name: `input.audio` is
/// `{"levels" {"voice" {"peak" 0.71 "rms" 0.32}}}`, absent without any.
pub type Levels = BTreeMap<String, Level>;

/// `input.audio` as JSON.
pub fn levels_json(levels: &Levels) -> Value {
    let of = |l: &Level| json!({"peak": l.peak, "rms": l.rms});
    json!({"levels": levels.iter().map(|(n, l)| (n.clone(), of(l))).collect::<Map<_, _>>()})
}

/// One player's input with nothing held or pressed, as it travels: what every
/// machine of an online game runs its first ticks on, before anybody's input
/// arrives. The browser takes it from here (web/net.js `neutral`).
pub fn neutral() -> Value {
    gay_formats::netcode::player_input(Input::default().to_json(0.0, 0))
}

impl Input {
    pub fn to_json(&self, dt: f64, tick: u64) -> Value {
        let mut keys = self.held.clone();
        let mut pressed = self.pressed.clone();
        let mut released = self.released.clone();
        for p in self.pads.values() {
            keys.extend(p.held.iter().chain(&p.stick_keys().collect::<Vec<_>>()).map(|b| format!("pad-{b}")));
            pressed.extend(p.pressed.iter().map(|b| format!("pad-{b}")));
            released.extend(p.released.iter().map(|b| format!("pad-{b}")));
        }
        let set = |s: &BTreeSet<String>| Value::Object(s.iter().map(|k| (k.clone(), Value::Bool(true))).collect());
        let mut v = json!({
            "dt": dt,
            "tick": tick,
            "keys": set(&keys),
            "pressed": set(&pressed),
            "released": set(&released),
            "repeated": set(&self.repeated),
            "mouse": {
                "x": self.mouse.0,
                "y": self.mouse.1,
                "down": self.held.contains("mouse-left"),
                "pressed": self.pressed.contains("mouse-left"),
                "released": self.released.contains("mouse-left"),
                "wheel": self.wheel.1,
                "wheel-x": self.wheel.0,
                "clicks": self.clicks,
                "dx": self.delta.0,
                "dy": self.delta.1,
                "locked": self.locked,
            },
            "text": self.text,
            "pads": self.pads.iter().map(|(id, p)| p.to_json(*id)).collect::<Vec<_>>(),
            "touches": self.touches.iter().map(|(id, t)| json!({
                "id": id, "x": t.x, "y": t.y, "pressed": t.pressed, "released": t.released,
            })).collect::<Vec<_>>(),
        });
        if let Some((w, h)) = self.screen {
            v["screen"] = json!({"width": w, "height": h});
        }
        if !self.paste.is_empty() {
            v["paste"] = json!(self.paste);
        }
        let times = self.press_times();
        if !times.is_empty() {
            v["press-times"] = times.into_iter().map(|(k, t)| (k, json!(t))).collect::<Map<_, _>>().into();
        }
        if let Some(w) = self.woke {
            v["woke"] = json!(w);
        }
        if let Some((t, c)) = &self.preedit {
            v["preedit"] = json!({"text": t, "cursor": c.map(|(a, b)| [a, b])});
        }
        if let Some(m) = &self.music {
            v["music"] = json!(m);
        }
        if let Some(l) = &self.levels {
            v["audio"] = levels_json(l);
        }
        if let Some(w) = &self.mouse_window {
            v["mouse"]["window"] = json!(w);
        }
        if let (Some(d), Value::Object(m)) = (&self.desk, &mut v) {
            m.extend(d.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        v
    }

    pub fn to_ysc(&self, dt: f64, tick: u64, keys: &mut YscKeyCache) -> YscMap {
        let keys_val = if self.pads.is_empty() {
            key_map(&self.held, keys)
        } else {
            let mut m = YscMap::default();
            for k in &self.held {
                m.insert(keys.intern(k), YscValue::Bool(true));
            }
            for p in self.pads.values() {
                for b in p.held.iter().copied().chain(p.stick_keys()) {
                    m.insert(keys.intern(&format!("pad-{b}")), YscValue::Bool(true));
                }
            }
            if m.is_empty() { keys.empty_map.clone() } else { YscValue::map(m) }
        };
        let pressed_val = if self.pads.is_empty() {
            key_map(&self.pressed, keys)
        } else {
            let mut m = YscMap::default();
            for k in &self.pressed {
                m.insert(keys.intern(k), YscValue::Bool(true));
            }
            for p in self.pads.values() {
                for b in &p.pressed {
                    m.insert(keys.intern(&format!("pad-{b}")), YscValue::Bool(true));
                }
            }
            if m.is_empty() { keys.empty_map.clone() } else { YscValue::map(m) }
        };
        let released_val = if self.pads.is_empty() {
            key_map(&self.released, keys)
        } else {
            let mut m = YscMap::default();
            for k in &self.released {
                m.insert(keys.intern(k), YscValue::Bool(true));
            }
            for p in self.pads.values() {
                for b in &p.released {
                    m.insert(keys.intern(&format!("pad-{b}")), YscValue::Bool(true));
                }
            }
            if m.is_empty() { keys.empty_map.clone() } else { YscValue::map(m) }
        };
        let repeated_val = key_map(&self.repeated, keys);
        // 11 entries (12 with `window`): from_distinct picks the form by length.
        let mut mouse_entries = vec![
            (keys.x.clone(), YscValue::Float(f64::from(self.mouse.0))),
            (keys.y.clone(), YscValue::Float(f64::from(self.mouse.1))),
            (keys.down.clone(), YscValue::Bool(self.held.contains("mouse-left"))),
            (keys.pressed.clone(), YscValue::Bool(self.pressed.contains("mouse-left"))),
            (keys.released.clone(), YscValue::Bool(self.released.contains("mouse-left"))),
            (keys.wheel.clone(), YscValue::Float(f64::from(self.wheel.1))),
            (keys.wheel_x.clone(), YscValue::Float(f64::from(self.wheel.0))),
            (keys.clicks.clone(), YscValue::Int(i64::from(self.clicks))),
            (keys.dx.clone(), YscValue::Float(f64::from(self.delta.0))),
            (keys.dy.clone(), YscValue::Float(f64::from(self.delta.1))),
            (keys.locked.clone(), YscValue::Bool(self.locked)),
        ];
        if let Some(w) = &self.mouse_window {
            mouse_entries.push((keys.intern("window"), YscValue::str(w)));
        }
        let mouse_val = YscValue::map(YscMap::from_distinct(mouse_entries));
        let text_val = if self.text.is_empty() {
            keys.empty_str.clone()
        } else {
            YscValue::str(&self.text)
        };
        let pads_val = if self.pads.is_empty() {
            keys.empty_vec.clone()
        } else {
            YscValue::vec(self.pads.iter().map(|(id, p)| p.to_ysc(*id, keys)).collect())
        };
        let touches_val = if self.touches.is_empty() {
            keys.empty_vec.clone()
        } else {
            YscValue::vec(
                self.touches
                    .iter()
                    .map(|(id, t)| {
                        YscValue::map(YscMap::from_distinct_small(vec![
                            (keys.id.clone(), YscValue::Int(i64::from(*id))),
                            (keys.x.clone(), YscValue::Float(f64::from(t.x))),
                            (keys.y.clone(), YscValue::Float(f64::from(t.y))),
                            (keys.pressed.clone(), YscValue::Bool(t.pressed)),
                            (keys.released.clone(), YscValue::Bool(t.released)),
                        ]))
                    })
                    .collect(),
            )
        };
        let tick_val = i64::try_from(tick).map(YscValue::Int).unwrap_or(YscValue::Float(tick as f64));
        let mut m = YscMap::default();
        m.insert(keys.dt.clone(), YscValue::Float(dt));
        m.insert(keys.tick.clone(), tick_val);
        m.insert(keys.keys.clone(), keys_val);
        m.insert(keys.pressed.clone(), pressed_val);
        m.insert(keys.released.clone(), released_val);
        m.insert(keys.repeated.clone(), repeated_val);
        m.insert(keys.mouse.clone(), mouse_val);
        m.insert(keys.text.clone(), text_val);
        m.insert(keys.pads.clone(), pads_val);
        m.insert(keys.touches.clone(), touches_val);
        if let Some((w, h)) = self.screen {
            let screen_val = YscValue::map(YscMap::from_distinct_small(vec![
                (keys.width.clone(), YscValue::Int(i64::from(w))),
                (keys.height.clone(), YscValue::Int(i64::from(h))),
            ]));
            m.insert(keys.screen.clone(), screen_val);
        }
        if !self.paste.is_empty() {
            m.insert(keys.paste.clone(), YscValue::str(&self.paste));
        }
        let times = self.press_times();
        if !times.is_empty() {
            let times = times.into_iter().map(|(k, t)| (keys.intern(&k), YscValue::Float(t))).collect();
            m.insert(keys.intern("press-times"), YscValue::map(YscMap::from_distinct(times)));
        }
        if let Some(w) = self.woke {
            m.insert(keys.woke.clone(), YscValue::str(w));
        }
        if let Some((t, c)) = &self.preedit {
            let cur = match c {
                Some((a, b)) => YscValue::vec(vec![YscValue::Int(*a as i64), YscValue::Int(*b as i64)]),
                None => YscValue::Nil,
            };
            m.insert(
                YscValue::str("preedit"),
                YscValue::map(YscMap::from_distinct_small(vec![(keys.text.clone(), YscValue::str(t)), (YscValue::str("cursor"), cur)])),
            );
        }
        if let Some(mu) = &self.music {
            m.insert(
                keys.music.clone(),
                YscValue::map(YscMap::from_distinct_small(vec![
                    (keys.name.clone(), YscValue::str(&mu.name)),
                    (YscValue::str("pos"), YscValue::Float(mu.pos)),
                    (YscValue::str("playing"), YscValue::Bool(mu.playing)),
                ])),
            );
        }
        if let Some(l) = &self.levels {
            m.insert(keys.intern("audio"), from_json_interned(&levels_json(l), keys));
        }
        if let Some(d) = &self.desk {
            for (k, v) in d {
                m.insert(keys.intern(k), from_json_interned(v, keys));
            }
        }
        m
    }

    /// input.press-times: when each key, mouse button and gamepad button in `pressed` went down,
    /// in seconds since [`tick_at`](Self::tick_at), to a tenth of a millisecond.
    fn press_times(&self) -> Vec<(String, f64)> {
        let Some(start) = self.tick_at else { return Vec::new() };
        let after = |t: &Duration| ((t.as_secs_f64() - start.as_secs_f64()) * 1e4).round() / 1e4;
        let keys = self.press_times.iter().map(|(k, t)| (k.clone(), after(t)));
        let pads = self.pads.values().flat_map(|p| &p.press_times).map(|(b, t)| (format!("pad-{b}"), after(t)));
        // Two gamepads' same button is one key: the first press counts.
        let mut all = BTreeMap::new();
        for (k, t) in keys.chain(pads) {
            all.entry(k).and_modify(|was: &mut f64| *was = was.min(t)).or_insert(t);
        }
        all.into_iter().collect()
    }

    /// Something happened that a turn-based game (tick-rate 0) updates on.
    pub fn has_edge(&self) -> bool {
        self.later.due
            || !self.pressed.is_empty()
            || !self.repeated.is_empty()
            || !self.text.is_empty()
            || !self.paste.is_empty()
            || self.preedit_changed
            || self.pads.values().any(|p| !p.pressed.is_empty())
            || self.touches.values().any(|t| t.pressed || t.released)
            || self.resized
            || self.desk_changed
    }

    /// What a turn-based game updates on, with config `wake: [mouse-move]`
    /// (`mouse_move`) also the mouse moving or a mouse button let go.
    pub fn wakes(&self, mouse_move: bool) -> bool {
        self.has_edge() || mouse_move && (self.moved || self.released.iter().any(|k| k.starts_with("mouse-")))
    }

    /// The mouse moved to (x, y), in canvas coordinates. While the pointer
    /// is locked the position stays (the motion comes from [`move_locked`](Self::move_locked)).
    pub fn move_mouse(&mut self, x: f32, y: f32) {
        if self.locked {
            return;
        }
        if (x, y) != self.mouse {
            if self.mouse_known {
                self.delta.0 += x - self.mouse.0;
                self.delta.1 += y - self.mouse.1;
            }
            self.mouse = (x, y);
            self.moved = true;
        }
        self.mouse_known = true;
    }

    /// The pointer left the window: where it comes back is not motion.
    pub fn mouse_left(&mut self) {
        self.mouse_known = false;
    }

    /// The pointer was locked or let go.
    pub fn set_locked(&mut self, on: bool) {
        if on != self.locked {
            self.locked = on;
            self.mouse_known = false;
            self.moved = true;
        }
    }

    /// The locked pointer moved by (dx, dy) canvas pixels.
    pub fn move_locked(&mut self, dx: f32, dy: f32) {
        if self.locked && (dx, dy) != (0.0, 0.0) {
            self.delta.0 += dx;
            self.delta.1 += dy;
            self.moved = true;
        }
    }

    /// A mouse button went down or up at `now`. A press counts its clicks:
    /// a press of the same button within CLICK_TIME and CLICK_SLOP of the
    /// last is the next click of a double or triple click.
    pub fn mouse_button(&mut self, name: &str, down: bool, now: Duration) {
        if down && !self.really_held(name) {
            let n = match &self.last_click {
                Some((b, t, (x, y), n))
                    if b == name
                        && now.saturating_sub(*t) <= CLICK_TIME
                        && (self.mouse.0 - x).abs() <= CLICK_SLOP
                        && (self.mouse.1 - y).abs() <= CLICK_SLOP =>
                {
                    (n + 1).min(3)
                }
                _ => 1,
            };
            self.last_click = Some((name.to_string(), now, self.mouse, n));
            self.event(Event::Click(name.to_string(), n, now));
        } else {
            self.key(name.to_string(), down, now);
        }
    }

    /// A touch went down (`phase` "start"), moved ("move"), or came up
    /// ("end", also for a cancelled touch) at (x, y) in canvas coordinates.
    /// `os_id` is the platform's id for the finger; games see small ids
    /// instead: the lowest one not in use, kept until the touch is gone.
    /// The first finger down while no other is also moves the mouse and
    /// holds `mouse-left`.
    pub fn touch(&mut self, os_id: u64, phase: &str, x: f32, y: f32, now: Duration) {
        let id = match (phase, self.touch_ids.get(&os_id)) {
            ("start", None) => {
                let id = (0..).find(|i| !self.touches.contains_key(i)).unwrap_or(0);
                self.touch_ids.insert(os_id, id);
                self.touches.insert(id, Touch { x, y, pressed: true, released: false });
                if self.mouse_touch.is_none() && !self.really_held("mouse-left") {
                    self.mouse_touch = Some(id);
                    // The finger comes down where it does: that jump is not motion.
                    self.mouse_left();
                    self.move_mouse(x, y);
                    self.mouse_button("mouse-left", true, now);
                }
                self.moved = true;
                return;
            }
            // A start for a finger already down (it can't happen) is a move.
            (_, Some(&id)) => id,
            // A move or end we never saw start (it began during a pause).
            (_, None) => return,
        };
        let Some(t) = self.touches.get_mut(&id) else { return };
        if (t.x, t.y) != (x, y) {
            (t.x, t.y) = (x, y);
            self.moved = true;
        }
        if phase == "end" {
            t.released = true;
        }
        let mouse = self.mouse_touch == Some(id);
        if mouse {
            self.move_mouse(x, y);
        }
        if phase == "end" {
            self.touch_ids.remove(&os_id);
            if mouse {
                self.mouse_touch = None;
                self.mouse_button("mouse-left", false, now);
                self.mouse_left();
            }
        }
    }

    /// The platform forgot a finger: a touch still down ends where it is.
    pub fn touch_gone(&mut self, os_id: u64, now: Duration) {
        if let Some(&Touch { x, y, .. }) = self.touch_ids.get(&os_id).and_then(|id| self.touches.get(id)) {
            self.touch(os_id, "end", x, y, now);
        }
    }

    /// The window lost focus: the OS sends the key and button ups to
    /// another window, so every held key and mouse button is released now
    /// and every touch ends, instead of staying held until pressed again.
    /// Gamepads are left alone: they keep reporting without focus.
    pub fn release_all(&mut self) {
        self.event(Event::AllUp);
        for t in self.touches.values_mut() {
            t.released = true;
        }
        self.touch_ids.clear();
        self.mouse_touch = None;
    }

    /// The update took this input: start on the next one's.
    pub fn clear_edges(&mut self) {
        self.pressed.clear();
        self.press_times.clear();
        self.released.clear();
        self.repeated.clear();
        self.wheel = (0.0, 0.0);
        self.delta = (0.0, 0.0);
        self.text.clear();
        self.resized = false;
        self.moved = false;
        self.paste.clear();
        self.woke = None;
        self.preedit_changed = false;
        self.desk_changed = false;
        if let Some(d) = &mut self.desk {
            d.remove("window-closed");
        }
        self.clicks = 0;
        for p in self.pads.values_mut() {
            p.pressed.clear();
            p.released.clear();
            p.press_times.clear();
        }
        self.clear_touch_edges();
        self.next_events();
    }

    /// Ended touches go; the rest are no longer just pressed.
    fn clear_touch_edges(&mut self) {
        self.touches.retain(|_, t| !t.released);
        for t in self.touches.values_mut() {
            t.pressed = false;
        }
    }

    /// A key or button went down or up at `now`.
    pub fn key(&mut self, name: String, down: bool, now: Duration) {
        self.event(if down { Event::Down(name, now) } else { Event::Up(name) });
    }

    /// A key press, which the OS may repeat while the key is held. Turn-based
    /// games (`repeat_presses`) also see each repeat as a press, so holding
    /// an arrow keeps stepping.
    pub fn key_press(&mut self, name: String, repeat: bool, repeat_presses: bool, now: Duration) {
        if repeat {
            self.event(Event::Repeat(name, repeat_presses));
        } else {
            self.key(name, true, now);
        }
    }

    /// Typed text. Enter stays in it as "\n" (a "\r" or "\r\n" too), so a
    /// line break keeps its place among the letters typed in the same update
    /// (#522). Other control characters (backspace, tab, escape) are left
    /// out; games see those as keys.
    pub fn type_text(&mut self, s: &str) {
        let mut text = String::new();
        let mut cr = false;
        for c in s.chars() {
            match c {
                '\n' if cr => {}
                '\r' | '\n' => text.push('\n'),
                c if c.is_control() => {}
                c => text.push(c),
            }
            cr = c == '\r';
        }
        if !text.is_empty() {
            self.event(Event::Text(text));
        }
    }

    /// Whether a key press's text is typing, from the modifiers held: Ctrl,
    /// Alt or Super with a letter is a shortcut, so its text is left out
    /// (#505). Ctrl and Alt together are AltGr on Windows and type, and so
    /// does Option on macOS (`option_types`).
    pub fn types_with(ctrl: bool, alt: bool, sup: bool, option_types: bool) -> bool {
        !sup && (ctrl == alt || (alt && option_types))
    }

    /// Text an IME committed: it reaches the game as typed text, and the
    /// preedit it composed is over.
    pub fn ime_commit(&mut self, s: &str) {
        self.type_text(s);
        self.ime_preedit("", None);
    }

    /// The IME's in-progress text, with its cursor or selection as byte
    /// offsets into it (winit's); empty text ends the preedit.
    pub fn ime_preedit(&mut self, s: &str, cursor: Option<(usize, usize)>) {
        let chars = |b: usize| s.get(..b).map_or(s.chars().count(), |p| p.chars().count());
        let new = (!s.is_empty()).then(|| (s.to_string(), cursor.map(|(a, b)| (chars(a), chars(b)))));
        if new != self.preedit {
            self.preedit_changed = true;
            self.preedit = new;
        }
    }

    /// Scroll by (x, y) lines, +y down. Each notch also presses `wheel-up`
    /// or `wheel-down` (and `wheel-left` / `wheel-right`).
    pub fn scroll(&mut self, x: f32, y: f32) {
        self.wheel.0 += x;
        self.wheel.1 += y;
        for (v, neg, pos) in [(x, "wheel-left", "wheel-right"), (y, "wheel-up", "wheel-down")] {
            if v < 0.0 {
                self.pressed.insert(neg.into());
            } else if v > 0.0 {
                self.pressed.insert(pos.into());
            }
        }
    }

    /// After a dev-tools pause: forget keys and edges from the pause, but
    /// keep the mouse position, what the gamepads hold, the fingers still
    /// down and the window size, since the OS will not report those again.
    pub fn reset_after_pause(&mut self) {
        let mut pads = std::mem::take(&mut self.pads);
        for p in pads.values_mut() {
            p.pressed.clear();
            p.released.clear();
            p.press_times.clear();
        }
        self.clear_touch_edges();
        let (touches, touch_ids) = (std::mem::take(&mut self.touches), std::mem::take(&mut self.touch_ids));
        // The mouse-driving finger lets go of mouse-left: held keys are forgotten too.
        *self = Input { mouse: self.mouse, pads, screen: self.screen, resized: self.resized, touches, touch_ids, ..Input::default() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_motion_and_lock() {
        let mut i = Input::default();
        // The first position is where the pointer is, not motion.
        i.move_mouse(100.0, 50.0);
        assert_eq!(i.to_json(0.0, 0)["mouse"]["dx"], 0.0);
        i.move_mouse(103.0, 46.0);
        i.move_mouse(105.0, 46.0);
        let m = &i.to_json(0.0, 0)["mouse"];
        assert_eq!((m["dx"].as_f64(), m["dy"].as_f64(), m["locked"].as_bool()), (Some(5.0), Some(-4.0), Some(false)));
        i.clear_edges();
        assert_eq!(i.to_json(0.0, 0)["mouse"]["dx"], 0.0);
        // Locked: the position stays and the raw motion counts.
        i.set_locked(true);
        i.move_mouse(300.0, 300.0);
        i.move_locked(7.0, 2.0);
        let m = &i.to_json(0.0, 0)["mouse"];
        assert_eq!((m["x"].as_f64(), m["dx"].as_f64(), m["dy"].as_f64(), m["locked"].as_bool()), (Some(105.0), Some(7.0), Some(2.0), Some(true)));
        // Let go: the jump to wherever the pointer is now is not motion.
        i.clear_edges();
        i.set_locked(false);
        i.move_mouse(10.0, 10.0);
        i.move_locked(50.0, 50.0);
        assert_eq!(i.to_json(0.0, 0)["mouse"]["dx"], 0.0);
        // Nor is coming back into the window somewhere else.
        i.mouse_left();
        i.move_mouse(400.0, 10.0);
        assert_eq!(i.to_json(0.0, 0)["mouse"]["dx"], 0.0);
    }

    #[test]
    fn mouse_buttons_are_keys() {
        let mut i = Input::default();
        i.key("mouse-right".into(), true, Duration::ZERO);
        i.key("mouse-left".into(), true, Duration::ZERO);
        let j = i.to_json(0.0, 0);
        assert_eq!(j["keys"]["mouse-right"], true);
        assert_eq!(j["pressed"]["mouse-right"], true);
        assert_eq!(j["mouse"]["down"], true);
        assert_eq!(j["mouse"]["pressed"], true);
        i.clear_edges();
        i.key("mouse-left".into(), false, Duration::ZERO);
        let j = i.to_json(0.0, 1);
        assert_eq!(j["mouse"]["down"], false);
        assert_eq!(j["mouse"]["released"], true);
        assert_eq!(j["released"]["mouse-left"], true);
        assert!(j["pressed"].as_object().unwrap().is_empty());
    }

    #[test]
    fn focus_loss_releases_everything() {
        let mut i = Input::default();
        let now = Duration::ZERO;
        i.key("alt".into(), true, Duration::ZERO);
        i.key("right".into(), true, Duration::ZERO);
        i.touch(7, "start", 5.0, 6.0, now);
        i.clear_edges();
        i.key_press("left".into(), false, false, Duration::ZERO);
        i.release_all();
        // Touches end now; the keys after the update that sees "left" down.
        let j = i.to_json(0.0, 0);
        assert_eq!(j["pressed"]["left"], true);
        assert_eq!(j["keys"]["left"], true);
        assert_eq!(j["touches"][0]["released"], true);
        i.clear_edges();
        assert!(i.has_edge());
        let j = i.to_json(0.0, 1);
        assert!(j["keys"].as_object().unwrap().is_empty());
        for k in ["alt", "right", "left", "mouse-left"] {
            assert_eq!(j["released"][k], true, "{k}");
        }
        assert_eq!(j["mouse"]["down"], false);
        i.clear_edges();
        let j = i.to_json(0.0, 2);
        assert!(j["released"].as_object().unwrap().is_empty());
        assert!(j["touches"].as_array().unwrap().is_empty());
        // The finger's late "end" (or a new finger) after focus came back.
        i.touch(7, "end", 5.0, 6.0, now);
        assert!(i.touches.is_empty());
        i.touch(8, "start", 1.0, 2.0, now);
        assert_eq!(i.to_json(0.0, 2)["mouse"]["down"], true);
    }

    #[test]
    fn wheel_and_text() {
        let mut i = Input::default();
        i.scroll(0.0, 1.0);
        i.scroll(0.0, 2.0);
        i.type_text("hé\u{8}");
        i.type_text("!");
        i.type_text("\r\n\tb\rc\n");
        assert!(i.has_edge());
        let j = i.to_json(0.0, 0);
        assert_eq!(j["mouse"]["wheel"], 3.0);
        assert_eq!(j["pressed"]["wheel-down"], true);
        assert_eq!(j["text"], "hé!\nb\nc\n");
        i.clear_edges();
        assert!(!i.has_edge());
        let j = i.to_json(0.0, 1);
        assert_eq!(j["mouse"]["wheel"], 0.0);
        assert_eq!(j["text"], "");
    }

    #[test]
    fn shortcuts_do_not_type() {
        let t = Input::types_with;
        assert!(t(false, false, false, false));
        assert!(!t(true, false, false, false), "ctrl+f");
        assert!(!t(false, true, false, false), "alt+f");
        assert!(t(false, true, false, true), "option+e on macOS");
        assert!(t(true, true, false, false), "AltGr on Windows");
        assert!(!t(false, false, true, true), "cmd+f");
    }

    #[test]
    fn repeats_are_not_presses() {
        let mut i = Input::default();
        i.key_press("backspace".into(), false, false, Duration::ZERO);
        i.clear_edges();
        i.key_press("backspace".into(), true, false, Duration::ZERO);
        let j = i.to_json(0.0, 0);
        assert_eq!(j["repeated"]["backspace"], true);
        assert!(j["pressed"].as_object().unwrap().is_empty());
        assert_eq!(j["keys"]["backspace"], true);
    }

    #[test]
    fn clicks_count_double_and_triple() {
        let t0 = Duration::from_secs(5);
        let ms = |n| t0 + Duration::from_millis(n);
        let mut i = Input::default();
        let click = |i: &mut Input, b: &str, at| {
            i.mouse_button(b, true, at);
            let n = i.to_json(0.0, 0)["mouse"]["clicks"].clone();
            i.mouse_button(b, false, at);
            i.clear_edges();
            n
        };
        assert_eq!(click(&mut i, "mouse-left", ms(0)), 1);
        assert_eq!(click(&mut i, "mouse-left", ms(300)), 2);
        assert_eq!(click(&mut i, "mouse-left", ms(600)), 3);
        assert_eq!(click(&mut i, "mouse-left", ms(900)), 3);
        assert_eq!(click(&mut i, "mouse-left", ms(1500)), 1);
        // Another button, or a press too far away, starts again.
        assert_eq!(click(&mut i, "mouse-right", ms(1600)), 1);
        assert_eq!(click(&mut i, "mouse-left", ms(1700)), 1);
        i.move_mouse(10.0, 0.0);
        assert_eq!(click(&mut i, "mouse-left", ms(1800)), 1);
        assert_eq!(i.to_json(0.0, 0)["mouse"]["clicks"], 0);
    }

    #[test]
    fn wake_on_mouse_move_and_paste() {
        let mut i = Input::default();
        i.move_mouse(0.0, 0.0);
        assert!(!i.wakes(true));
        i.move_mouse(3.0, 4.0);
        assert!(!i.wakes(false));
        assert!(i.wakes(true));
        i.clear_edges();
        i.key("mouse-left".into(), true, Duration::ZERO);
        i.clear_edges();
        i.key("mouse-left".into(), false, Duration::ZERO);
        assert!(!i.wakes(false));
        assert!(i.wakes(true));
        i.clear_edges();
        assert!(i.to_json(0.0, 0).get("paste").is_none());
        i.paste = "hi".into();
        assert!(i.wakes(false));
        assert_eq!(i.to_json(0.0, 0)["paste"], "hi");
        i.clear_edges();
        assert!(!i.wakes(true));
    }

    #[test]
    fn a_finger_the_platform_drops_is_released_where_it_was() {
        let now = Duration::ZERO;
        let mut i = Input::default();
        i.touch(9001, "start", 10.0, 20.0, now);
        i.clear_edges();
        i.touch_gone(9001, now);
        let j = i.to_json(0.0, 0);
        assert_eq!(j["touches"], json!([{"id": 0, "x": 10.0, "y": 20.0, "pressed": false, "released": true}]));
        assert_eq!(j["mouse"]["released"], true);
        // Again, or a finger never seen: nothing happens.
        i.clear_edges();
        i.touch_gone(9001, now);
        i.touch_gone(5, now);
        assert!(!i.has_edge());
        assert_eq!(i.to_json(0.0, 1)["touches"], json!([]));
    }

    #[test]
    fn touches_to_input() {
        let now = Duration::ZERO;
        let mut i = Input::default();
        assert_eq!(i.to_json(0.0, 0)["touches"], json!([]));
        // Two fingers: OS ids become 0 and 1, and the first drives the mouse.
        i.touch(9001, "start", 10.0, 20.0, now);
        i.touch(42, "start", 30.0, 40.0, now);
        assert!(i.has_edge());
        let j = i.to_json(0.0, 0);
        assert_eq!(j["touches"], json!([
            {"id": 0, "x": 10.0, "y": 20.0, "pressed": true, "released": false},
            {"id": 1, "x": 30.0, "y": 40.0, "pressed": true, "released": false},
        ]));
        assert_eq!((j["mouse"]["x"].clone(), j["mouse"]["y"].clone()), (json!(10.0), json!(20.0)));
        assert_eq!(j["mouse"]["pressed"], true);
        assert_eq!(j["mouse"]["clicks"], 1);
        // Moves: only the first finger moves the mouse. Moving is not an
        // edge, but wakes a game that asked for mouse moves.
        i.clear_edges();
        i.touch(9001, "move", 11.0, 21.0, now);
        i.touch(42, "move", 50.0, 60.0, now);
        assert!(!i.has_edge() && !i.wakes(false) && i.wakes(true));
        let j = i.to_json(0.0, 1);
        assert_eq!(j["touches"][1], json!({"id": 1, "x": 50.0, "y": 60.0, "pressed": false, "released": false}));
        assert_eq!(j["mouse"]["x"], 11.0);
        assert_eq!(j["mouse"]["down"], true);
        // The first finger lifts: released once (and the mouse button), then gone.
        i.clear_edges();
        i.touch(9001, "end", 12.0, 22.0, now);
        assert!(i.has_edge());
        let j = i.to_json(0.0, 2);
        assert_eq!(j["touches"][0], json!({"id": 0, "x": 12.0, "y": 22.0, "pressed": false, "released": true}));
        assert_eq!(j["mouse"]["released"], true);
        i.clear_edges();
        let j = i.to_json(0.0, 3);
        assert_eq!(j["touches"].as_array().unwrap().len(), 1);
        assert_eq!(j["touches"][0]["id"], 1);
        assert_eq!(j["mouse"]["down"], false);
        // A new finger takes the lowest free id, and drives the mouse again
        // since no other finger does.
        i.touch(7, "start", 1.0, 2.0, now);
        let j = i.to_json(0.0, 4);
        assert_eq!(j["touches"][0], json!({"id": 0, "x": 1.0, "y": 2.0, "pressed": true, "released": false}));
        assert_eq!(j["mouse"]["down"], true);
        // A tap within one update: pressed and released together.
        i.clear_edges();
        i.touch(8, "start", 5.0, 5.0, now);
        i.touch(8, "end", 5.0, 5.0, now);
        let j = i.to_json(0.0, 5);
        assert_eq!(j["touches"][2], json!({"id": 2, "x": 5.0, "y": 5.0, "pressed": true, "released": true}));
        // Unknown fingers (down before a pause) are ignored; a pause keeps
        // the fingers still down.
        i.touch(12345, "end", 0.0, 0.0, now);
        i.reset_after_pause();
        let j = i.to_json(0.0, 6);
        let ids: Vec<_> = j["touches"].as_array().unwrap().iter().map(|t| t["id"].clone()).collect();
        assert_eq!(ids, [json!(0), json!(1)]);
        i.touch(42, "end", 50.0, 60.0, now);
        assert_eq!(i.to_json(0.0, 7)["touches"][1]["released"], true);
    }

    #[test]
    fn music_is_input_only_when_set() {
        let mut i = Input::default();
        assert!(i.to_json(0.0, 0).get("music").is_none());
        i.music = Some(MusicState { name: "waltz".into(), pos: 3.5, playing: true });
        assert_eq!(i.to_json(0.0, 0)["music"], json!({"name": "waltz", "pos": 3.5, "playing": true}));
        let ysc = i.to_ysc(0.0, 0, &mut YscKeyCache::default());
        let j = gay_ys_host::gay_ys::value::to_json(&YscValue::map(ysc));
        assert_eq!(j["music"], i.to_json(0.0, 0)["music"]);
    }

    #[test]
    fn levels_are_input_only_with_meters() {
        let mut i = Input::default();
        assert!(i.to_json(0.0, 0).get("audio").is_none());
        i.levels = Some(Levels::from([("tr0".into(), Level { peak: 0.71, rms: 0.0 })]));
        let want = json!({"levels": {"tr0": {"peak": 0.71, "rms": 0.0}}});
        assert_eq!(i.to_json(0.0, 0)["audio"], want);
        let ysc = i.to_ysc(0.0, 0, &mut YscKeyCache::default());
        assert_eq!(gay_ys_host::gay_ys::value::to_json(&YscValue::map(ysc))["audio"], want);
    }

    #[test]
    fn pads_become_keys() {
        let mut i = Input::default();
        let mut p = Pad { name: "Test Pad".into(), ..Pad::default() };
        p.press("a", Duration::ZERO);
        p.set_axis(0, -0.8, Duration::ZERO);
        p.set_axis(1, 0.1234567, Duration::ZERO);
        i.pads.insert(0, p);
        assert!(i.has_edge());
        let j = i.to_json(0.0, 0);
        assert_eq!(j["keys"]["pad-a"], true);
        assert_eq!(j["pressed"]["pad-a"], true);
        assert_eq!(j["keys"]["pad-lstick-left"], true);
        assert_eq!(j["pressed"]["pad-lstick-left"], true);
        let pad = &j["pads"][0];
        assert_eq!(pad["name"], "Test Pad");
        assert_eq!(pad["buttons"]["a"], true);
        assert_eq!(pad["buttons"]["lstick-left"], true);
        assert_eq!(pad["axes"]["lx"], -0.8);
        assert_eq!(pad["axes"]["ly"], 0.123);
        i.clear_edges();
        let p = i.pads.get_mut(&0).unwrap();
        p.set_axis(0, -0.3, Duration::ZERO);
        p.release("a");
        p.release("a");
        let j = i.to_json(0.0, 1);
        assert_eq!(j["released"]["pad-lstick-left"], true);
        assert_eq!(j["released"]["pad-a"], true);
        assert!(j["keys"].as_object().unwrap().is_empty());
        i.reset_after_pause();
        assert_eq!(i.pads.len(), 1);
    }

    #[test]
    fn input_to_ysc_matches_from_json() {
        let mut cache = YscKeyCache::default();
        let default_inp = Input::default();
        assert_eq!(
            YscValue::map(default_inp.to_ysc(1.0 / 60.0, 0, &mut cache)),
            gay_ys_host::gay_ys::value::from_json(&default_inp.to_json(1.0 / 60.0, 0)),
        );

        let mut inp = Input::default();
        let now = Duration::ZERO;
        inp.key("w".into(), true, Duration::ZERO);
        inp.key("space".into(), true, Duration::ZERO);
        inp.key("space".into(), false, Duration::ZERO);
        inp.repeated.insert("w".into());
        inp.move_mouse(123.5, 45.25);
        inp.mouse_button("mouse-left", true, now);
        inp.wheel = (1.5, -2.0);
        inp.text = "hi".into();
        inp.paste = "pasted".into();
        inp.screen = Some((1280, 720));
        inp.touch(1, "start", 10.0, 20.0, now);
        inp.touch(2, "start", 30.0, 40.0, now);
        inp.touch(2, "end", 30.0, 40.0, now);
        let mut pad = Pad { name: "Pad One".into(), ..Pad::default() };
        pad.press("a", Duration::ZERO);
        pad.set_axis(0, -0.8, Duration::ZERO);
        pad.set_axis(1, 0.12345, Duration::ZERO);
        pad.release("b");
        inp.pads.insert(0, pad);

        let dt = 1.0 / 60.0;
        let tick = 42;
        assert_eq!(
            YscValue::map(inp.to_ysc(dt, tick, &mut cache)),
            gay_ys_host::gay_ys::value::from_json(&inp.to_json(dt, tick)),
        );
        // Second call exercises cached keys in YscKeyCache.
        assert_eq!(
            YscValue::map(inp.to_ysc(dt, tick + 1, &mut cache)),
            gay_ys_host::gay_ys::value::from_json(&inp.to_json(dt, tick + 1)),
        );
    }

    #[test]
    fn key_map_large_set_matches_json() {
        let mut cache = YscKeyCache::default();
        let mut inp = Input::default();
        for k in ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"] {
            inp.key(k.into(), true, Duration::ZERO);
        }
        assert_eq!(
            YscValue::map(inp.to_ysc(1.0 / 60.0, 0, &mut cache)),
            gay_ys_host::gay_ys::value::from_json(&inp.to_json(1.0 / 60.0, 0)),
        );
    }

    #[test]
    fn ysc_key_cache_caps_dynamic_entries() {
        let mut cache = YscKeyCache::default();
        for i in 0..4100 {
            let k = format!("k{i}");
            assert_eq!(cache.intern(&k), YscValue::str(&k));
        }
        assert_eq!(cache.dynamic.len(), 4096);
    }

    #[test]
    fn ime_commit_is_typed_text_and_preedit_is_a_level() {
        let mut inp = Input::default();
        inp.ime_preedit("ni\u{3042}x", Some((0, 5)));
        let j = inp.to_json(0.0, 0);
        assert_eq!(j["preedit"], json!({"text": "ni\u{3042}x", "cursor": [0, 3]}));
        assert!(inp.has_edge());
        inp.clear_edges();
        assert!(!inp.has_edge());
        assert!(inp.to_json(0.0, 1)["preedit"].is_object(), "stays until the IME changes it");
        inp.ime_commit("\u{4f60}\u{597d}");
        let j = inp.to_json(0.0, 2);
        assert_eq!(j["text"], "\u{4f60}\u{597d}");
        assert!(j.get("preedit").is_none());
        assert!(inp.has_edge());
        inp.clear_edges();
        inp.ime_preedit("", None);
        assert!(!inp.has_edge(), "no preedit to end");
    }
}
