//! The desktop app: the window, its ticks and events, online play, recordings, and the
//! commands that run a game (`gay run`, `edit`, `shot`). src/main.rs parses the command line and
//! starts one of them.

use super::*;
use gay_core::platform::native_now;
use gay_shell::clock::{Clock, IDLE_POLL};

mod agent;
mod args;
mod editor;
pub(crate) mod effects;
mod events;
mod headless;
mod netplay;
mod online;
mod recording;
mod remote;
mod run;
mod take;
mod tick;
pub(crate) use self::{args::*, editor::*, effects::*, headless::*, netplay::*, recording::*, run::*, take::*};

pub(crate) struct Win {
    pub(crate) window: Arc<dyn Window>,
    pub(crate) surface: wgpu::Surface<'static>,
    pub(crate) surface_config: wgpu::SurfaceConfiguration,
    pub(crate) gpu: gay_render::gpu::Gpu,
    /// How the window looks now (config `decorations` and the rest).
    pub(crate) looks: gay_desktop::windowfx::Looks,
    /// The adapter the GPU came from (extra windows' surfaces ask it).
    pub(crate) adapter: wgpu::Adapter,
}

pub(crate) struct App {
    pub(crate) game: Game,
    pub(crate) instance: wgpu::Instance,
    pub(crate) win: Option<Win>,
    /// The game's other windows (multi-window games, crates/gay-desktop/src/desk.rs).
    pub(crate) desk: gay_desktop::desk::Desk,
    pub(crate) input: Input,
    pub(crate) gamepads: gay_desktop::gamepad::Gamepads,
    /// The cursor the game asked for (`cursor` effects).
    pub(crate) cursors: gay_desktop::windowfx::Cursors,
    /// When the game updates (crates/gay-shell).
    pub(crate) clock: Clock,
    /// The last update left out its view ([`App::tick_local`]).
    pub(crate) view_late: bool,
    /// The picture may have changed since the last frame drawn (an update,
    /// a reload, a window event): `about_to_wait` asks for a frame only
    /// then (#471, #492).
    pub(crate) dirty: bool,
    pub(crate) last_reload_check: Instant,
    pub(crate) record: Option<std::fs::File>,
    /// The inputs a `take: true` game keeps (a `run` only: replays bring the recorded answers).
    pub(crate) take: Option<TakeKeeper>,
    pub(crate) replay: Option<VecDeque<Value>>,
    pub(crate) reported_error: Option<String>,
    pub(crate) dev: devtools::Devtools,
    pub(crate) audio: Audio,
    /// For a resizable game: the logical size of the last update's input,
    /// so the frame matches the state (replays keep the recorded size).
    pub(crate) screen: Option<(u32, u32)>,
    /// `fullscreen` from config, to notice it changing on reload.
    pub(crate) cfg_fullscreen: bool,
    /// Online play, when the game was started with `--net` or joined a
    /// room from the lobby.
    pub(crate) net: Option<NetPlay>,
    /// The relay's lobby (`--relay`, or `relay` in config).
    pub(crate) lobby: Option<net::Lobby>,
    /// The player's own save slots, put aside while online.
    pub(crate) offline_saves: Option<Saves>,
    /// The last input.lobby, so a turn-based game updates when it changes.
    pub(crate) last_lobby: Value,
    /// The tick being run replays the past (catching up after rejoining).
    pub(crate) quiet: bool,
    /// For the `copy` effect and Ctrl+V / Cmd+V (input.paste).
    pub(crate) clipboard: gay_desktop::clipboard::Clipboard,
    /// Modifier keys held, for Ctrl+V / Cmd+V.
    pub(crate) mods: winit::keyboard::ModifiersState,
    /// The game asked to be asked before the window closes (an `ask-close`
    /// effect, for unsaved work): closing the window sends input.close.
    pub(crate) ask_close: bool,
    /// The window was asked to close: the next update gets input.close.
    pub(crate) close_asked: bool,
    /// The window is closing (close requested, or the game's `quit` effect):
    /// the event loop exits and the surface is left alone.
    pub(crate) closing: bool,
    /// A resizable game's zoom (the `content-scale` effect): its logical
    /// size is the window over the display's scale factor times this.
    pub(crate) content_scale: f64,
    /// The games this game hosts (`game` effects, `viewport` commands).
    pub(crate) hosts: host::Hosts,
    /// Launched by another game: its requests on stdin (src/window_link.rs).
    pub(crate) link: Option<window_link::Link>,
    /// `--remote`: linked to an editor on another machine (src/remote/, app/remote.rs).
    pub(crate) remote: Option<crate::remote::Remote>,
    /// The inputs kept for the other end of that link, when it asked for them (src/remote/kept.rs).
    pub(crate) kept: Option<crate::remote::Kept>,
    /// The save slots the game had when it was first kept: it plays on copies of them from then on.
    pub(crate) own_slots: Option<serde_json::Map<String, Value>>,
    /// Its files the editor sent, laid over the game's folder (src/remote/sync.rs).
    pub(crate) remote_files: Option<gay_core::platform::Overlay<gay_desktop::os::Desktop>>,
    /// An agent connected to the editor's window (app/agent.rs).
    pub(crate) agent: agent::Agent,
    /// Draw problems already printed: each is printed once, not every frame.
    pub(crate) reported_draw: std::collections::HashSet<String>,
    /// A bundled game (started with no arguments): a YS error gets a
    /// screen for players and a crash log (crates/gay-desktop/src/crash.rs).
    pub(crate) bundled: bool,
    /// That screen, for the error being shown.
    pub(crate) player_error: Option<String>,
    /// It is the desktop's wallpaper (`--wallpaper`): no gamepads, whose buttons are another game's,
    /// and no crash screen, which no key could close.
    pub(crate) wallpaper: bool,
    /// The engine panicked: the crash screen's text. The game no longer runs.
    pub(crate) crashed: Option<String>,
    /// An error that stopped the engine inside the event loop (no window,
    /// no GPU); `run_window` returns it.
    pub(crate) fatal: Option<anyhow::Error>,
    /// `GAY_ENGINE_CRASH_TEST`: panic at this tick, to try the crash screen.
    pub(crate) crash_test: Option<u64>,
    /// Frames of the crash screen still to draw: a few, not one, since a
    /// frame can fail to show (no texture, or a driver that shows frames
    /// late); after them it is drawn when the window asks.
    pub(crate) crash_frames: u8,
    /// `--vfx-quality`, over the game's `vfx-quality` config.
    pub(crate) vfx_quality: Option<f64>,
}

/// `zoom: auto`: the biggest whole zoom at which a `canvas` sized window
/// fits a `screen` (both in logical pixels), leaving room for the window's
/// frame and the desktop's bars; at least 1.
pub(crate) fn auto_zoom(canvas: (u32, u32), screen: (f64, f64)) -> f64 {
    let fit = (screen.0 * 0.9 / canvas.0.max(1) as f64).min(screen.1 * 0.85 / canvas.1.max(1) as f64);
    if fit.is_finite() { fit.floor().max(1.0) } else { 1.0 }
}

/// The event loop. A game that places its windows (`window-moves`) runs
/// through X11 on a Wayland desktop that has XWayland, since Wayland can't
/// tell a window where it is or move it.
pub(crate) fn event_loop(window_moves: bool) -> Result<EventLoop> {
    #[cfg(target_os = "linux")]
    if window_moves && std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var_os("DISPLAY").is_some() {
        use winit::platform::x11::EventLoopBuilderExtX11;
        return EventLoop::builder().with_x11().build().context(NO_DISPLAY);
    }
    let _ = window_moves;
    EventLoop::new().context(NO_DISPLAY)
}

/// What to say when no window can be opened.
pub(crate) const NO_DISPLAY: &str = "could not open a window (on Linux: is a desktop running, with DISPLAY or WAYLAND_DISPLAY set?)";

/// What to tell a player whose machine has no GPU the engine can use.
pub(crate) const NO_GPU: &str = "no graphics adapter the engine can use. GAY Engine draws with Vulkan, Metal, \
DirectX 12 or OpenGL; updating the graphics drivers usually fixes this";
