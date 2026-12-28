//! What the player did in the page, gathered by the desktop's own rules
//! (crates/gay-core/src/input.rs): web/engine.js hands on the browser's events, and
//! [`WebInput::take`] gives the next update its input.
//!
//! Positions are in canvas pixels and times in milliseconds
//! (`performance.now()`, `Event.timeStamp`).

use gay_core::input::{Input, Pad};
use std::time::Duration;
use wasm_bindgen::prelude::*;

/// The buttons of the browser's "standard" gamepad layout, in its order,
/// named as in crates/gay-desktop/src/gamepad.rs.
const PAD_BUTTONS: [&str; 17] =
    ["a", "b", "x", "y", "lb", "rb", "lt", "rt", "back", "start", "l3", "r3", "up", "down", "left", "right", "guide"];

/// `MouseEvent.button`, by key name.
const MOUSE_BUTTONS: [&str; 5] = ["mouse-left", "mouse-middle", "mouse-right", "mouse-back", "mouse-forward"];

fn at(ms: f64) -> Duration {
    Duration::try_from_secs_f64(ms / 1000.0).unwrap_or_default()
}

#[wasm_bindgen]
#[derive(Default)]
pub struct WebInput {
    input: Input,
}

#[wasm_bindgen]
impl WebInput {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a key press with these modifiers types its character.
    #[wasm_bindgen(js_name = typesWith)]
    pub fn types_with(ctrl: bool, alt: bool, meta: bool, option_types: bool) -> bool {
        Input::types_with(ctrl, alt, meta, option_types)
    }

    /// A key went down at `now`; `turns` in a turn-based game, where a held key's
    /// repeats are presses too.
    #[wasm_bindgen(js_name = keyDown)]
    pub fn key_down(&mut self, name: &str, repeat: bool, turns: bool, now: f64) {
        self.input.key_press(name.into(), repeat, turns, at(now));
    }

    #[wasm_bindgen(js_name = keyUp)]
    pub fn key_up(&mut self, name: &str, now: f64) {
        self.input.key(name.into(), false, at(now));
    }

    /// Typed text.
    #[wasm_bindgen(js_name = typeText)]
    pub fn type_text(&mut self, text: &str) {
        self.input.type_text(text);
    }

    /// Clipboard text.
    pub fn paste(&mut self, text: &str) {
        self.input.paste.push_str(text);
    }

    /// Text an IME committed: typed, and its composition is over.
    #[wasm_bindgen(js_name = imeCommit)]
    pub fn ime_commit(&mut self, text: &str) {
        self.input.ime_commit(text);
    }

    /// The text an IME is composing, with the cursor at its end; empty text
    /// ends the composition.
    #[wasm_bindgen(js_name = imePreedit)]
    pub fn ime_preedit(&mut self, text: &str) {
        self.input.ime_preedit(text, Some((text.len(), text.len())));
    }

    /// The mouse is at (x, y).
    #[wasm_bindgen(js_name = moveMouse)]
    pub fn move_mouse(&mut self, x: f32, y: f32) {
        self.input.move_mouse(x, y);
    }

    /// The locked pointer moved by (dx, dy).
    #[wasm_bindgen(js_name = moveLocked)]
    pub fn move_locked(&mut self, dx: f32, dy: f32) {
        self.input.move_locked(dx, dy);
    }

    /// The mouse went elsewhere: where it comes back is not motion.
    #[wasm_bindgen(js_name = mouseLeft)]
    pub fn mouse_left(&mut self) {
        self.input.mouse_left();
    }

    /// The pointer was locked or let go.
    #[wasm_bindgen(js_name = setLocked)]
    pub fn set_locked(&mut self, on: bool) {
        self.input.set_locked(on);
    }

    /// A mouse button (`MouseEvent.button`) went down or up at `now`.
    #[wasm_bindgen(js_name = mouseButton)]
    pub fn mouse_button(&mut self, button: usize, down: bool, now: f64) {
        if let Some(name) = MOUSE_BUTTONS.get(button) {
            self.input.mouse_button(name, down, at(now));
        }
    }

    /// The wheel turned, in lines: +y down, +x right.
    pub fn wheel(&mut self, x: f32, y: f32) {
        self.input.scroll(x, y);
    }

    /// A finger (`PointerEvent.pointerId`) went down (`phase` "start"),
    /// moved ("move") or came up or was cancelled ("end").
    pub fn touch(&mut self, id: i32, phase: &str, x: f32, y: f32, now: f64) {
        self.input.touch(u64::from(id.cast_unsigned()), phase, x, y, at(now));
    }

    /// The focus went elsewhere: everything held is let go.
    #[wasm_bindgen(js_name = releaseAll)]
    pub fn release_all(&mut self) {
        self.input.release_all();
    }

    /// Gamepad `id` as it is now: its buttons held, a bit each in the
    /// standard layout's order, and lx ly rx ry lt rt. It last changed at `changed`
    /// (`Gamepad.timestamp`). True when it is new.
    pub fn pad(&mut self, id: usize, name: &str, held: u32, axes: &[f32], changed: f64) -> bool {
        let new = !self.input.pads.contains_key(&id);
        let pad = self.input.pads.entry(id).or_insert_with(|| Pad { name: name.into(), ..Pad::default() });
        for (i, b) in PAD_BUTTONS.into_iter().enumerate() {
            if held >> i & 1 == 1 {
                pad.press(b, at(changed));
            } else {
                pad.release(b);
            }
        }
        for (i, v) in axes.iter().take(pad.axes.len()).enumerate() {
            pad.set_axis(i, *v, at(changed));
        }
        new
    }

    /// The gamepads still there, by id; the others were unplugged.
    #[wasm_bindgen(js_name = keepPads)]
    pub fn keep_pads(&mut self, ids: &[u32]) {
        self.input.pads.retain(|id, _| ids.iter().any(|i| *i as usize == *id));
    }

    /// Whether a gamepad's button went down since the last update.
    #[wasm_bindgen(js_name = padPressed)]
    pub fn pad_pressed(&self) -> bool {
        self.input.pads.values().any(|p| !p.pressed.is_empty())
    }

    /// Something a turn-based game updates on.
    #[wasm_bindgen(js_name = hasEdge)]
    pub fn has_edge(&self) -> bool {
        self.input.has_edge()
    }

    /// [`has_edge`](Self::has_edge), and with `mouse_move` (config
    /// `wake: [mouse-move]`) the mouse moving or a button let go.
    pub fn wakes(&self, mouse_move: bool) -> bool {
        self.input.wakes(mouse_move)
    }

    /// Forget what was pressed and typed, and what waits: only what is held stays.
    #[wasm_bindgen(js_name = forgetEdges)]
    pub fn forget_edges(&mut self) {
        self.input.forget_edges();
    }

    /// The next update's input as JSON; what happens from now on is for the
    /// one after it. The page adds what it knows itself (`screen`,
    /// `windows`, `music`...). `start` is when the time the update stands for
    /// began, for `press-times`; without one there are none.
    pub fn take(&mut self, dt: f64, tick: f64, start: Option<f64>) -> String {
        self.input.tick_at = start.map(at);
        let input = self.input.to_json(dt, tick as u64).to_string();
        self.input.clear_edges();
        input
    }
}
