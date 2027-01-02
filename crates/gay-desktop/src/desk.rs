//! A game's windows on the desktop (multi-window games): extra windows the
//! game opens with `window` effects, each showing one of the view's
//! canvases, and what the game reads back about every window and monitor
//! (`input.windows`, `input.monitors`, `input.window-moves`,
//! `input.window-closed`, `input.mouse.window`).
//!
//! The view stays one view: an extra window stretches a named canvas over
//! itself ([`crate::gpu::Gpu::show_canvas`]), so the renderer draws nothing
//! new. Positions and sizes are desktop logical pixels (physical pixels
//! divided by the main window's scale factor), and they come back to the
//! game as input, so replays and online play see the same windows.
//!
//! Windows are made only with the event loop at hand, so `window` effects
//! wait in [`Desk::queue`] until [`Desk::flush`] runs in `about_to_wait`.

use crate::windowfx::WindowLooks;
use crate::windowfx::Looks;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::monitor::MonitorHandle;
use winit::window::{Window, WindowId};

/// The main window's id in `input.windows` and `window` effects.
pub const MAIN: &str = "main";

/// The most extra windows a game may have open.
pub const MAX_WINDOWS: usize = 16;

/// One extra window.
pub struct Extra {
    pub window: Arc<dyn Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// The canvas it shows.
    pub canvas: String,
    looks: Looks,
    /// It could be made see-through (the driver offered an alpha mode).
    see_through: bool,
    /// Where it was asked to be when it opened: placed once more when it
    /// first moves, since its frame (and so where its inside starts) is
    /// only known once the window manager has framed it.
    place_again: Option<(f64, f64)>,
}

/// What a `window` effect asks for, read from its value.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ask {
    pub id: String,
    pub canvas: Option<String>,
    pub xy: Option<(f64, f64)>,
    pub size: Option<(f64, f64)>,
    pub title: Option<String>,
    pub transparent: Option<bool>,
    pub decorations: Option<bool>,
    pub always_on_top: Option<bool>,
    pub click_through: Option<bool>,
    pub mouse_area: Option<[f64; 4]>,
    pub focus: bool,
}

/// Read a `window` effect's value: `{id canvas xy size title transparent
/// decorations always-on-top click-through mouse-area focus}`, all but `id` optional.
pub fn parse_window(v: &Value) -> Result<Ask, String> {
    let id = v.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| format!("window needs an id, not {v}"))?;
    let pair = |k: &str| -> Result<Option<(f64, f64)>, String> {
        match v.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(p) => match p.as_array().map(|a| a.iter().map(Value::as_f64).collect::<Vec<_>>()).as_deref() {
                Some([Some(a), Some(b)]) if a.is_finite() && b.is_finite() => Ok(Some((*a, *b))),
                _ => Err(format!("window {k} needs [x y], not {p}")),
            },
        }
    };
    let mouse_area = match v.get("mouse-area") {
        None | Some(Value::Null) => None,
        Some(a) => {
            let n: Vec<f64> = a.as_array().into_iter().flatten().filter_map(Value::as_f64).filter(|n| n.is_finite()).collect();
            Some(<[f64; 4]>::try_from(n).map_err(|_| format!("window mouse-area needs [x y w h], not {a}"))?)
        }
    };
    let flag = |k: &str| v.get(k).and_then(Value::as_bool);
    let size = pair("size")?;
    if size.is_some_and(|(w, h)| w < 1.0 || h < 1.0) {
        return Err(format!("window size needs at least 1 x 1, not {}", v["size"]));
    }
    Ok(Ask {
        id: id.to_string(),
        canvas: v.get("canvas").and_then(Value::as_str).map(str::to_string),
        xy: pair("xy")?,
        size,
        title: v.get("title").and_then(Value::as_str).map(str::to_string),
        transparent: flag("transparent"),
        decorations: flag("decorations"),
        always_on_top: flag("always-on-top"),
        click_through: flag("click-through"),
        mouse_area,
        focus: flag("focus").unwrap_or(false),
    })
}

/// The game's windows past the main one, and what it reads about them.
#[derive(Default)]
pub struct Desk {
    pub extras: BTreeMap<String, Extra>,
    /// `window` and `window-close` effects waiting for the event loop.
    queued: Vec<Value>,
    /// Extra windows the player closed since the last update.
    closed: Vec<String>,
    /// The game reads windows: config `window-moves`, or it opened one.
    pub used: bool,
    /// Window positions can be read and set here (not on Wayland).
    pub moves: bool,
    /// Something about the windows changed since the last update.
    pub changed: bool,
    /// The window the mouse is over: MAIN or an extra's id.
    pub mouse_in: Option<String>,
}

impl Desk {
    /// `used` from the start: config `window-moves`.
    pub fn new(used: bool) -> Desk {
        Desk { used, ..Default::default() }
    }

    /// Keep a frame's `window` and `window-close` effects for [`flush`](Self::flush).
    pub fn queue(&mut self, e: &Value) {
        self.used = true;
        self.queued.push(e.clone());
    }

    pub fn has_queued(&self) -> bool {
        !self.queued.is_empty()
    }

    /// The extra window with this winit id, by its game id.
    pub fn id_of(&self, w: WindowId) -> Option<&str> {
        self.extras.iter().find(|(_, e)| e.window.id() == w).map(|(k, _)| k.as_str())
    }

    /// The player closed an extra window: drop it, and tell the next update.
    pub fn close(&mut self, id: &str) {
        if self.extras.remove(id).is_some() {
            self.closed.push(id.to_string());
            self.changed = true;
            if self.mouse_in.as_deref() == Some(id) {
                self.mouse_in = None;
            }
        }
    }

    /// Carry out the queued effects: open, change or close windows. `main`
    /// is the main window (a `window` effect with id `main` moves or sizes
    /// it, `scale` is its scale factor). The new surfaces use `gpu`'s format.
    pub fn flush(&mut self, el: &dyn ActiveEventLoop, main: &dyn Window, instance: &wgpu::Instance, adapter: &wgpu::Adapter, gpu: &mut crate::gpu::Gpu) {
        let scale = main.scale_factor().max(0.01);
        for e in std::mem::take(&mut self.queued) {
            if let Some(id) = e.get("window-close") {
                match id.as_str() {
                    Some(MAIN) => gay_formats::note!("window-close: the main window closes with a quit effect"),
                    Some(id) => {
                        self.extras.remove(id);
                        self.changed = true;
                    }
                    None => gay_formats::note!("window-close needs a window id, not {id}"),
                }
                continue;
            }
            let ask = match parse_window(&e["window"]) {
                Ok(a) => a,
                Err(m) => {
                    gay_formats::note!("{m}");
                    continue;
                }
            };
            self.changed = true;
            if ask.id == MAIN {
                if ask.canvas.is_some() {
                    gay_formats::note!("window: the main window shows the view, not a canvas");
                }
                place(main, &ask, scale, self.moves, (0, 0));
                continue;
            }
            if let Some(x) = self.extras.get_mut(&ask.id) {
                if let Some(c) = &ask.canvas {
                    x.canvas = c.clone();
                }
                if ask.transparent.is_some_and(|t| t != x.looks.transparent) {
                    gay_formats::note!("window {}: transparent is set when a window opens", ask.id);
                }
                let looks = Looks {
                    transparent: x.looks.transparent,
                    decorations: ask.decorations.unwrap_or(x.looks.decorations),
                    always_on_top: ask.always_on_top.unwrap_or(x.looks.always_on_top),
                    click_through: ask.click_through.unwrap_or(x.looks.click_through),
                };
                looks.apply(&x.looks, &*x.window);
                x.looks = looks;
                place(&*x.window, &ask, scale, self.moves, frame_of(main, x.looks.decorations));
                continue;
            }
            if self.extras.len() >= MAX_WINDOWS {
                gay_formats::note!("window {}: a game may open {MAX_WINDOWS} windows at most", ask.id);
                continue;
            }
            let Some(canvas) = ask.canvas.clone() else {
                gay_formats::note!("window {}: a new window needs the canvas it shows", ask.id);
                continue;
            };
            match open(el, main, instance, adapter, gpu, &ask, canvas, scale) {
                Ok(mut x) => {
                    // Again, now that the window exists; its frame may not
                    // be known yet, so the main window's stands in, and it
                    // is placed once more when it first moves (`moved`).
                    if ask.xy.is_some() && self.moves {
                        place(&*x.window, &Ask { size: None, title: None, focus: false, ..ask.clone() }, scale, true, frame_of(main, x.looks.decorations));
                        x.place_again = ask.xy;
                    }
                    self.extras.insert(ask.id.clone(), x);
                }
                Err(m) => gay_formats::note!("window {}: {m}", ask.id),
            }
        }
    }

    /// An extra window moved: the first time, the window manager has
    /// framed it, so it is placed where it was asked to be once more.
    pub fn moved(&mut self, id: &str, main: &dyn Window) {
        self.changed = true;
        if let Some(x) = self.extras.get_mut(id)
            && let Some(xy) = x.place_again.take()
        {
            let scale = main.scale_factor().max(0.01);
            let ask = Ask { id: id.to_string(), xy: Some(xy), ..Default::default() };
            place(&*x.window, &ask, scale, self.moves, frame_of(main, x.looks.decorations));
        }
    }

    /// A window was resized: its surface follows.
    pub fn resized(&mut self, id: &str, gpu: &crate::gpu::Gpu, w: u32, h: u32) {
        if let Some(x) = self.extras.get_mut(id)
            && w > 0
            && h > 0
        {
            x.config.width = w;
            x.config.height = h;
            x.surface.configure(&gpu.device, &x.config);
            self.changed = true;
        }
    }

    /// Draw each extra window: its canvas stretched over it.
    pub fn present(&mut self, gpu: &mut crate::gpu::Gpu) {
        for x in self.extras.values_mut() {
            let frame = match x.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
                _ => {
                    x.surface.configure(&gpu.device, &x.config);
                    continue;
                }
            };
            let view = frame.texture.create_view(&Default::default());
            gpu.show_canvas(&x.canvas, &view, x.see_through);
            x.window.pre_present_notify();
            gpu.queue.present(frame);
        }
    }

    /// What the next update reads about the windows, as top-level input
    /// keys, or None while the game uses none. Clears the closed list.
    pub fn input(&mut self, main: &dyn Window) -> Option<Map<String, Value>> {
        if !self.used {
            return None;
        }
        let scale = main.scale_factor().max(0.01);
        let mut windows = Map::new();
        windows.insert(MAIN.to_string(), about(main, scale, self.moves));
        for (id, x) in &self.extras {
            let mut w = about(&*x.window, scale, self.moves);
            w["canvas"] = json!(x.canvas);
            windows.insert(id.clone(), w);
        }
        let monitors: Vec<Value> = main
            .available_monitors()
            .map(|m| {
                let p = m.position().unwrap_or_default();
                let s = monitor_size(&m);
                json!({
                    "xy": [round(p.x as f64 / scale), round(p.y as f64 / scale)],
                    "size": [round(s.width as f64 / scale), round(s.height as f64 / scale)],
                    "scale": m.scale_factor(),
                    "primary": main.primary_monitor().is_some_and(|pm| pm == m),
                })
            })
            .collect();
        let mut out = Map::new();
        out.insert("windows".into(), Value::Object(windows));
        out.insert("monitors".into(), json!(monitors));
        out.insert("window-moves".into(), json!(self.moves));
        if !self.closed.is_empty() {
            out.insert("window-closed".into(), json!(std::mem::take(&mut self.closed)));
        }
        self.changed = false;
        Some(out)
    }
}

/// Desktop logical pixels, to a hundredth.
fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// A monitor's size in physical pixels (nothing when the platform doesn't tell).
pub fn monitor_size(m: &MonitorHandle) -> PhysicalSize<u32> {
    m.current_video_mode().map(|v| v.size()).unwrap_or_default()
}

/// Where a window's inside starts on the desktop, in physical pixels; an
/// error where the platform doesn't tell (Wayland).
fn inner_position(w: &dyn Window) -> Result<PhysicalPosition<i32>, winit::error::RequestError> {
    let (o, i) = (w.outer_position()?, w.surface_position());
    Ok(PhysicalPosition::new(o.x + i.x, o.y + i.y))
}

/// One window as `input.windows` shows it.
fn about(w: &dyn Window, scale: f64, moves: bool) -> Value {
    let size = w.surface_size();
    let mut v = json!({
        "size": [round(size.width as f64 / scale), round(size.height as f64 / scale)],
        "focused": w.has_focus(),
    });
    if moves && let Ok(p) = inner_position(w) {
        v["xy"] = json!([round(p.x as f64 / scale), round(p.y as f64 / scale)]);
    }
    v
}

/// Where a window's inside starts in its frame, in physical pixels, when
/// that looks right (a title bar and border, not a window still unframed).
fn frame(w: &dyn Window) -> Option<(i32, i32)> {
    let i = w.surface_position();
    let (dx, dy) = (i.x, i.y);
    ((0..=64).contains(&dx) && (0..=160).contains(&dy) && (dx, dy) != (0, 0)).then_some((dx, dy))
}

/// The frame to assume for a new window: none without decorations, else
/// the main window's (the same window manager frames both).
fn frame_of(main: &dyn Window, decorations: bool) -> (i32, i32) {
    if decorations { frame(main).unwrap_or((0, 0)) } else { (0, 0) }
}

/// Move, size, retitle or focus a window as `ask` says. `guess` is its
/// frame when it can't be read from the window yet.
fn place(w: &dyn Window, ask: &Ask, scale: f64, moves: bool, guess: (i32, i32)) {
    if let (Some((x, y)), true) = (ask.xy, moves) {
        // `xy` is where the inside starts; winit places the frame.
        let (dx, dy) = if w.is_decorated() { frame(w).unwrap_or(guess) } else { (0, 0) };
        w.set_outer_position(PhysicalPosition::new((x * scale).round() as i32 - dx, (y * scale).round() as i32 - dy).into());
    }
    if let Some((sw, sh)) = ask.size {
        let _ = w.request_surface_size(LogicalSize::new(sw * scale / w.scale_factor().max(0.01), sh * scale / w.scale_factor().max(0.01)).into());
    }
    #[cfg(target_os = "linux")]
    if let Some(a) = ask.mouse_area {
        crate::wallpaper::mouse_area(w, a);
    }
    if let Some(t) = &ask.title {
        w.set_title(t);
    }
    if ask.focus {
        w.focus_window();
    }
}

/// Open a new extra window showing `canvas`.
#[allow(clippy::too_many_arguments, reason = "the event loop's and wgpu's handles, which the caller borrows apart")]
fn open(
    el: &dyn ActiveEventLoop,
    main: &dyn Window,
    instance: &wgpu::Instance,
    adapter: &wgpu::Adapter,
    gpu: &mut crate::gpu::Gpu,
    ask: &Ask,
    canvas: String,
    scale: f64,
) -> Result<Extra, String> {
    let looks = Looks {
        transparent: ask.transparent.unwrap_or(false),
        decorations: ask.decorations.unwrap_or(true),
        always_on_top: ask.always_on_top.unwrap_or(false),
        click_through: ask.click_through.unwrap_or(false),
    };
    let size = ask.size.or_else(|| gpu.canvas_size(&canvas).map(|(w, h)| (w as f64, h as f64))).unwrap_or((320.0, 240.0));
    let k = main.scale_factor().max(0.01);
    let mut attrs = crate::windowfx::attributes()
        .with_title(ask.title.clone().unwrap_or_else(|| main.title()))
        .with_surface_size(LogicalSize::new(size.0 * scale / k, size.1 * scale / k))
        .with_transparent(looks.transparent)
        .with_decorations(looks.decorations)
        .with_window_level(looks.level())
        .with_active(ask.focus);
    if let Some((x, y)) = ask.xy {
        attrs = attrs.with_position(LogicalPosition::new(x * scale / k, y * scale / k));
    }
    let window = Arc::<dyn Window>::from(el.create_window(attrs).map_err(|e| e.to_string())?);
    looks.apply(&Looks { click_through: false, ..looks }, &*window);
    let surface = instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
    let px = window.surface_size();
    let mut config = surface
        .get_default_config(adapter, px.width.max(1), px.height.max(1))
        .ok_or("the graphics adapter can't draw to this window")?;
    config.format = gpu.format;
    let mut see_through = false;
    if looks.transparent {
        match crate::gpu::see_through_mode(&surface.get_capabilities(adapter).alpha_modes) {
            Some(m) => {
                config.alpha_mode = m;
                see_through = true;
            }
            None => gay_formats::note!("window {}: this graphics driver only draws opaque windows", ask.id),
        }
    }
    surface.configure(&gpu.device, &config);
    window.request_redraw();
    Ok(Extra { window, surface, config, canvas, looks, see_through, place_again: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_effects_read_their_fields() {
        let a = parse_window(&json!({"id": "pond", "canvas": "pond", "xy": [10, 20.5], "size": [240, 180], "transparent": true, "focus": true})).unwrap();
        assert_eq!(a.id, "pond");
        assert_eq!(a.canvas.as_deref(), Some("pond"));
        assert_eq!((a.xy, a.size), (Some((10.0, 20.5)), Some((240.0, 180.0))));
        assert_eq!((a.transparent, a.decorations, a.focus), (Some(true), None, true));
        assert_eq!(parse_window(&json!({"id": "a", "mouse-area": [1, 2, 3.5, 4]})).unwrap().mouse_area, Some([1.0, 2.0, 3.5, 4.0]));
        assert!(parse_window(&json!({"id": "a", "mouse-area": [1, 2]})).unwrap_err().contains("[x y w h]"));
        assert!(parse_window(&json!({"canvas": "c"})).unwrap_err().contains("needs an id"));
        assert!(parse_window(&json!({"id": "a", "xy": [1]})).unwrap_err().contains("[x y]"));
        assert!(parse_window(&json!({"id": "a", "size": [0, 5]})).unwrap_err().contains("at least 1 x 1"));
    }

    #[test]
    fn only_window_effects_are_queued() {
        let mut d = Desk::default();
        for e in [json!({"window": {"id": "a", "canvas": "a"}}), json!({"window-close": "b"})] {
            d.queue(&e);
        }
        assert_eq!(d.queued.len(), 2);
        assert!(d.used && d.has_queued());
    }
}
