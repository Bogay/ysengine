//! A game as the desktop's wallpaper on Linux (`gay run --wallpaper`, docs/wallpaper.md): an event
//! loop over a `wlr-layer-shell` surface below every window. It gives the app winit's own traits
//! (`ActiveEventLoop`, `Window`), so the app runs as it does in a window.
//!
//! A frame is drawn only after the compositor asked for one (a frame callback). While it asks for
//! none, because nothing of the wallpaper shows, the app isn't called at all: the game stands still.
//! It stands still too while a window is over it or the battery is in use (`rest.rs`).
//!
//! A floating window (`window: {floating: true}`, [`Opts::float`]) is the same with a small surface above the
//! others, which the game and the mouse move (`float.rs`).

mod cosmic;
mod float;
mod hyprland;
mod rest;
mod wayland;
mod window;

use smithay_client_toolkit as sctk;
use sctk::compositor::{CompositorState, FrameCallbackData, Region};
use sctk::output::OutputState;
use sctk::reexports::client::globals::registry_queue_init;
use sctk::reexports::client::protocol::{wl_output::WlOutput, wl_surface::WlSurface};
use sctk::reexports::client::{Connection, EventQueue, QueueHandle};
use sctk::reexports::protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, wp_fractional_scale_v1::WpFractionalScaleV1};
use sctk::reexports::protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use sctk::registry::RegistryState;
use sctk::seat::SeatState;
use sctk::seat::pointer::cursor_shape::CursorShapeManager;
use sctk::seat::relative_pointer::RelativePointerState;
use sctk::shell::WaylandSurface;
use sctk::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface};
use cosmic::{Cosmic, Watch};
use float::{Area, Spot};
use rest::Rest;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wayland::{Cut, State};
pub use window::mouse_area;
use window::{Display, ID, Loop, Picture, Shared};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, StartCause, WindowEvent};
use winit::event_loop::ControlFlow;

/// No frame asked for in this long: nothing of the wallpaper shows.
const HIDDEN_AFTER: Duration = Duration::from_millis(400);
/// A hidden wallpaper draws one frame this often: a frame that couldn't be presented asked for no
/// callback, and would leave the game standing still for good.
const TRY_AGAIN: Duration = Duration::from_secs(10);
/// As `TRY_AGAIN` for a floating window, whose game goes on slowly: it may have something to tell.
const STILL_AWAKE: Duration = Duration::from_millis(250);
/// How long after losing its screen the wallpaper looks for one.
const SCREEN_GONE: Duration = Duration::from_millis(300);
/// On a new surface or size the game plays this long whatever is over it, for a picture to stand
/// still on: its models and textures load while it draws.
const FIRST: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Default)]
pub struct Opts {
    /// The screen's name (`DP-1`); the compositor's choice without it.
    pub screen: Option<String>,
    /// The most frames a second.
    pub fps: Option<f64>,
    /// The picture's size over the screen's (0.5: a quarter of the pixels).
    pub scale: Option<f64>,
    /// Width over height, for a game that keeps its shape: the picture covers the screen and is cut.
    pub cover: Option<f64>,
    /// The mouse over the desktop goes to the game.
    pub mouse: bool,
    /// Play on below windows and on battery.
    pub always: bool,
    /// Not a wallpaper: a window of this size in logical pixels that floats above the others.
    pub float: Option<(u32, u32)>,
}

/// The wallpaper's surface. The app's window holds it, so it outlives the GPU's surface on it.
#[derive(Debug)]
struct Surface {
    viewport: WpViewport,
    fraction: Option<WpFractionalScaleV1>,
    _watch: Option<Watch>,
    layer: LayerSurface,
    display: Display,
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.viewport.destroy();
        if let Some(f) = &self.fraction {
            f.destroy();
        }
    }
}

/// What makes surfaces.
struct Globals {
    compositor: CompositorState,
    shell: LayerShell,
    viewporter: WpViewporter,
    fractions: Option<WpFractionalScaleManagerV1>,
    cosmic: Option<Cosmic>,
}

impl Globals {
    fn surface(&self, display: &Display, qh: &QueueHandle<State>, output: Option<&WlOutput>, mouse: Option<&[[i32; 4]]>, spot: Option<&mut Spot>) -> Result<Surface, String> {
        let s = self.compositor.create_surface(qh);
        let viewport = self.viewporter.get_viewport(&s, qh, ());
        let fraction = self.fractions.as_ref().map(|m| m.get_fractional_scale(&s, qh, s.clone()));
        self.take_mouse(&s, mouse)?;
        let (layer, name) = if spot.is_some() { (Layer::Top, "gay-floating") } else { (Layer::Background, "gay-wallpaper") };
        let layer = self.shell.create_layer_surface(qh, s, layer, Some(name), output);
        layer.set_anchor(if spot.is_some() { Anchor::TOP | Anchor::LEFT } else { Anchor::all() });
        if let Some(spot) = spot {
            spot.apply(&layer);
        }
        // Under the panels too, not beside them.
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();
        let watch = self.cosmic.as_ref().map(|c| c.watch(&layer, qh));
        Ok(Surface { viewport, fraction, _watch: watch, layer, display: display.clone() })
    }

    /// The mouse reaches these parts of the surface (None: all of it), and elsewhere what is under it.
    fn take_mouse(&self, s: &WlSurface, parts: Option<&[[i32; 4]]>) -> Result<(), String> {
        let region = match parts {
            None => None,
            Some(parts) => {
                let r = Region::new(&self.compositor).map_err(|e| e.to_string())?;
                parts.iter().for_each(|&[x, y, w, h]| r.add(x, y, w, h));
                Some(r)
            }
        };
        s.set_input_region(region.as_ref().map(Region::wl_region));
        Ok(())
    }
}

struct Run<'a> {
    app: &'a mut dyn ApplicationHandler,
    opts: &'a Opts,
    globals: Globals,
    queue: EventQueue<State>,
    st: State,
    el: Loop,
    rest: Rest,
}

/// Run `app` as the wallpaper until it exits. An error is for the player: no Wayland, a desktop
/// without wallpapers of this kind, an unknown screen, or a desktop that went away.
pub fn run(app: &mut dyn ApplicationHandler, opts: &Opts) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("--wallpaper needs a Wayland desktop: {e}"))?;
    let (globals, mut queue): (_, EventQueue<State>) = registry_queue_init(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let missing = "--wallpaper: this desktop has no wlr-layer-shell, which Hyprland, Sway, COSMIC, KDE Plasma and others have and GNOME doesn't";
    let made = Globals {
        compositor: CompositorState::bind(&globals, &qh).map_err(|e| e.to_string())?,
        shell: LayerShell::bind(&globals, &qh).map_err(|_| missing.to_string())?,
        viewporter: globals.bind(&qh, 1..=1, ()).map_err(|_| "--wallpaper: this desktop has no wp_viewporter".to_string())?,
        fractions: globals.bind(&qh, 1..=1, ()).ok(),
        cosmic: if opts.always { None } else { Cosmic::bind(&globals, &qh) },
    };
    let mut st = State {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        seats: SeatState::new(&globals, &qh),
        pointer: None, shapes: CursorShapeManager::bind(&globals, &qh).ok(), shape: None, relative: RelativePointerState::bind(&globals, &qh), moves: None, moved: (0.0, 0.0), mouse: None, surface: None, size: None, resized: false, whole: 1, exact: None, closed: false, asked: None, output: None, screens: false, over: Default::default(), events: vec![], cut: Cut::default(),
    };
    queue.roundtrip(&mut st).map_err(gone)?;
    // A name that is wrong now is a mistake; one that goes later comes back with its screen.
    if let Some(n) = &opts.screen && st.screen(n).is_none() {
        return Err(format!("--screen {n}: there is no such screen; there are {}", st.screen_names().join(", ")));
    }
    let el = Loop {
        shared: Arc::new(Shared { picture: Mutex::new(Picture { size: (1, 1), factor: 1.0 }), redraw: AtomicBool::new(true), spot: Mutex::new(opts.float.map(Spot::new)) }),
        display: Display(conn),
        next: RefCell::new(None), flow: Cell::new(ControlFlow::Wait), exit: Cell::new(false),
    };
    if opts.float.is_some() {
        // winit has the screens before the first window, and a game's zoom may go by them.
        el.shared.with_spot(|s| s.area = st.outputs.outputs().next().and_then(|o| st.outputs.info(&o)).map(|i| Area::of(&i)).unwrap_or_default());
    }
    let mut run = Run { app, opts, globals: made, queue, st, el, rest: Rest::new(opts.always) };
    run.app.new_events(&run.el, StartCause::Init);
    while !run.el.exit.get() {
        let Some(surface) = run.open()? else { continue };
        run.show(&surface)?;
    }
    Ok(())
}

fn gone(e: impl std::fmt::Display) -> String {
    format!("the desktop went away: {e}")
}

impl State {
    fn screen_names(&self) -> Vec<String> {
        self.outputs.outputs().filter_map(|o| self.outputs.info(&o)?.name).collect()
    }
    /// The name of the screen the wallpaper is on.
    fn on(&self) -> Option<String> {
        self.outputs.info(self.output.as_ref()?)?.name
    }
    fn screen(&self, name: &str) -> Option<WlOutput> {
        self.outputs.outputs().find(|o| self.outputs.info(o).and_then(|i| i.name).as_deref() == Some(name))
    }
}

impl Run<'_> {
    /// A surface on the screen asked for, once there is one, with a size; None when it was taken
    /// away before that.
    fn open(&mut self) -> Result<Option<Arc<Surface>>, String> {
        let output = loop {
            match &self.opts.screen {
                Some(n) => if let Some(o) = self.st.screen(n) { break Some(o) },
                None => if let Some(o) = self.st.outputs.outputs().next() {
                    // A floating window's place is told from its screen's corner: that has to be known.
                    break self.opts.float.map(|_| o);
                },
            }
            self.queue.blocking_dispatch(&mut self.st).map_err(gone)?;
        };
        let area = output.as_ref().and_then(|o| self.st.outputs.info(o)).map(|i| Area::of(&i)).unwrap_or_default();
        let mut spot = self.el.shared.spot();
        if let Some(s) = spot.as_mut() {
            s.on(area);
        }
        let mouse = match spot.as_ref() {
            Some(s) => s.touchable(),
            None => (!self.opts.mouse).then(Vec::new),
        };
        let surface = Arc::new(self.globals.surface(&self.el.display, &self.queue.handle(), output.as_ref(), mouse.as_deref(), spot.as_mut())?);
        drop(spot);
        self.st.renew(Some(surface.layer.wl_surface().clone()));
        while self.st.size.is_none() && !self.st.closed {
            self.queue.blocking_dispatch(&mut self.st).map_err(gone)?;
        }
        if self.st.closed {
            self.lost()?;
            return Ok(None);
        }
        self.fit(&surface);
        self.rest.moved();
        *self.el.next.borrow_mut() = Some(surface.clone());
        // The first time the app makes its window, later it moves it to this surface.
        self.app.can_create_surfaces(&self.el);
        Ok(Some(surface))
    }

    /// The screen went: give the compositor a moment to say which ones are left.
    fn lost(&mut self) -> Result<(), String> {
        self.st.renew(None);
        let until = Instant::now() + SCREEN_GONE;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            self.wait(Some(left))?;
        }
        Ok(())
    }

    /// The picture's size for the screen's, and the part of it that shows.
    fn fit(&mut self, s: &Surface) {
        let Some(size) = self.st.size else { return };
        let factor = self.st.exact.unwrap_or(f64::from(self.st.whole)) * self.opts.scale.unwrap_or(1.0);
        self.st.cut = Cut::of(size, factor, self.opts.cover);
        let (x, y, w, h) = self.st.cut.shown;
        // Both wait for the next frame, which has the new size.
        s.viewport.set_source(x, y, w, h);
        s.viewport.set_destination(size.0 as i32, size.1 as i32);
        self.el.shared.set_picture(Picture { size: self.st.cut.picture, factor });
        self.el.shared.redraw.store(true, Ordering::Relaxed);
        self.st.resized = false;
    }

    /// Handle what the compositor sent, waiting for it or for news of the windows at most `wait`
    /// (None: until something comes).
    fn wait(&mut self, wait: Option<Duration>) -> Result<(), String> {
        self.queue.flush().map_err(gone)?;
        if self.queue.dispatch_pending(&mut self.st).map_err(gone)? == 0
            && let Some(guard) = self.queue.prepare_read()
        {
            let fd = guard.connection_fd();
            let news = self.rest.fd();
            let mut fds: Vec<_> = [Some(&fd), news.as_ref()].into_iter().flatten().map(|f| rustix::event::PollFd::new(f, rustix::event::PollFlags::IN)).collect();
            let t = wait.map(|d| rustix::event::Timespec { tv_sec: d.as_secs() as _, tv_nsec: d.subsec_nanos() as _ });
            if rustix::event::poll(&mut fds, t.as_ref()).unwrap_or(0) > 0 && fds.first().is_some_and(|f| !f.revents().is_empty()) {
                // A read that fails for good is reported by the dispatch below.
                let _ = guard.read();
            }
        }
        self.queue.dispatch_pending(&mut self.st).map_err(gone)?;
        Ok(())
    }

    /// Play on `surface` until the app exits or the surface is taken away.
    fn show(&mut self, surface: &Surface) -> Result<(), String> {
        let again = if self.opts.float.is_some() { STILL_AWAKE } else { TRY_AGAIN };
        let gap = self.opts.fps.map_or(Duration::ZERO, |f| Duration::from_secs_f64(1.0 / f));
        let mut drawn: Option<Instant> = None;
        let mut since = Instant::now();
        while !self.el.exit.get() {
            if self.st.closed {
                return self.lost();
            }
            let now = Instant::now();
            if self.st.resized {
                since = now;
            }
            let (still, look) = self.rest.now(self.st.on().as_deref(), !self.st.over.is_empty());
            if still && now >= since + FIRST {
                // A button let go meanwhile is let go; clicks and where the mouse went don't wait.
                self.st.events.retain(|e| matches!(e, WindowEvent::PointerButton { state: ElementState::Released, .. } | WindowEvent::PointerLeft { .. }));
                self.wait(look.map(|t| t.saturating_duration_since(now)))?;
                continue;
            }
            let due = drawn.map_or(now, |t| t + gap);
            let wake = match (self.st.asked, self.el.flow.get()) {
                (Some(t), _) if now >= t + HIDDEN_AFTER => Some(t + again),
                // Hidden is noticed even when the game has nothing to do.
                (Some(t), flow) => Some(t + HIDDEN_AFTER).min(at(flow, now).or(Some(t + HIDDEN_AFTER))),
                (None, flow) if self.el.shared.redraw.load(Ordering::Relaxed) => Some(at(flow, now).map_or(due, |t| t.min(due))),
                (None, flow) => at(flow, now),
            };
            let wake = wake.into_iter().chain(look).min();
            self.wait(wake.map(|t| t.saturating_duration_since(now)))?;
            if let Some(t) = self.st.asked {
                if t.elapsed() >= again {
                    self.st.asked = None;
                    self.el.shared.redraw.store(true, Ordering::Relaxed);
                } else if t.elapsed() >= HIDDEN_AFTER {
                    continue;
                }
            }
            if self.st.closed {
                continue;
            }
            self.step(surface, &mut drawn, gap);
        }
        Ok(())
    }

    fn step(&mut self, surface: &Surface, drawn: &mut Option<Instant>, gap: Duration) {
        if self.st.screens && let Some(i) = self.st.output.as_ref().and_then(|o| self.st.outputs.info(o)) {
            self.st.screens = false;
            self.el.shared.with_spot(|s| s.on(Area::of(&i)));
        }
        let (app, el) = (&mut *self.app, &self.el);
        app.new_events(el, StartCause::Poll);
        if self.st.resized {
            self.fit(surface);
            self.app.window_event(&self.el, ID, WindowEvent::SurfaceResized(self.st.cut.picture.into()));
        }
        for e in std::mem::take(&mut self.st.events) {
            self.app.window_event(&self.el, ID, e);
        }
        self.hold();
        // A frame a little early rather than a whole refresh late.
        let due = drawn.is_none_or(|t| t.elapsed() + Duration::from_millis(1) >= gap);
        if self.st.asked.is_none() && due && self.el.shared.redraw.swap(false, Ordering::Relaxed) {
            // The app's next present carries this request.
            let s = surface.layer.wl_surface();
            self.el.shared.with_spot(|spot| if spot.changed {
                spot.apply(&surface.layer);
                // A region that can't be made leaves the one there is.
                let _ = self.globals.take_mouse(s, spot.touchable().as_deref());
            });
            s.frame(&self.queue.handle(), FrameCallbackData(s.clone()));
            let now = Instant::now();
            (self.st.asked, *drawn) = (Some(now), Some(now));
            self.app.window_event(&self.el, ID, WindowEvent::RedrawRequested);
        }
        self.app.about_to_wait(&self.el);
    }
}

impl Run<'_> {
    /// The mouse moves a floating window it holds. By how far the mouse went, since where it is on a
    /// window that moves is told in two ways: Sway tells it from where the window was at the press.
    fn hold(&mut self) {
        let (mouse, by) = (self.st.mouse, std::mem::take(&mut self.st.moved));
        let changed = self.el.shared.with_spot(|s| {
            match mouse {
                Some((at, true)) => s.follow(at, by),
                _ => (s.held, s.grab) = (None, false),
            }
            s.changed
        });
        if changed == Some(true) {
            self.el.shared.redraw.store(true, Ordering::Relaxed);
        }
    }
}

/// Whether this is a Wayland desktop that can show a floating window.
pub fn can_float() -> bool {
    let Ok(conn) = Connection::connect_to_env() else { return false };
    let Ok((globals, queue)) = registry_queue_init::<State>(&conn) else { return false };
    LayerShell::bind(&globals, &queue.handle()).is_ok() && globals.contents().with_list(|l| l.iter().any(|g| g.interface == "wp_viewporter"))
}

/// When a control flow wants the app called again.
fn at(flow: ControlFlow, now: Instant) -> Option<Instant> {
    match flow {
        ControlFlow::Wait => None,
        ControlFlow::Poll => Some(now),
        ControlFlow::WaitUntil(t) => Some(t),
    }
}
