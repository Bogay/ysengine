//! winit's `Window` and `ActiveEventLoop` over a layer surface. What a wallpaper can't do (move, take
//! the focus, hold the pointer) does nothing or says that it isn't supported.

use super::Surface;
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use smithay_client_toolkit::reexports::client::{Connection, Proxy};
use smithay_client_toolkit::shell::WaylandSurface;
use winit::cursor::{Cursor, CustomCursor, CustomCursorSource};
use winit::dpi::{PhysicalInsets, PhysicalPosition, PhysicalSize, Position, Size};
use winit::error::{CreateWindowError, CustomCursorError, NotSupportedError, RequestError};
use winit::event_loop::{ActiveEventLoop, ControlFlow, DeviceEvents, EventLoopProxy, EventLoopProxyProvider, OwnedDisplayHandle};
use winit::monitor::{Fullscreen, MonitorHandle};
use winit::raw_window_handle as rwh;
use winit::window::*;

/// The one window's id.
pub(super) const ID: WindowId = WindowId::from_raw(1);

/// The picture's size in pixels, and how many of them a logical pixel has.
#[derive(Debug, Clone, Copy)]
pub(super) struct Picture {
    pub size: (u32, u32),
    pub factor: f64,
}

/// What the loop tells the window and the window the loop.
#[derive(Debug)]
pub(super) struct Shared {
    pub picture: Mutex<Picture>,
    pub redraw: AtomicBool,
}

impl Shared {
    fn picture(&self) -> Picture {
        *self.picture.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn set_picture(&self, p: Picture) {
        *self.picture.lock().unwrap_or_else(PoisonError::into_inner) = p;
    }
}

#[derive(Debug, Clone)]
pub(super) struct Display(pub Connection);

impl rwh::HasDisplayHandle for Display {
    fn display_handle(&self) -> Result<rwh::DisplayHandle<'_>, rwh::HandleError> {
        let p = NonNull::new(self.0.backend().display_ptr().cast()).ok_or(rwh::HandleError::Unavailable)?;
        // SAFETY: `self` keeps the connection for as long as the handle is borrowed.
        Ok(unsafe { rwh::DisplayHandle::borrow_raw(rwh::WaylandDisplayHandle::new(p).into()) })
    }
}

impl rwh::HasWindowHandle for Surface {
    fn window_handle(&self) -> Result<rwh::WindowHandle<'_>, rwh::HandleError> {
        let p = NonNull::new(self.layer.wl_surface().id().as_ptr().cast()).ok_or(rwh::HandleError::Unavailable)?;
        // SAFETY: the wl_surface lives as long as `self`, which the handle borrows.
        Ok(unsafe { rwh::WindowHandle::borrow_raw(rwh::WaylandWindowHandle::new(p).into()) })
    }
}

#[derive(Debug)]
struct Wallpaper {
    shared: Arc<Shared>,
    surface: Arc<Surface>,
}

fn no<T>(what: &'static str) -> Result<T, RequestError> {
    Err(NotSupportedError::new(what).into())
}

impl Window for Wallpaper {
    fn window_type(&self) -> WindowType { WindowType::Window }
    fn id(&self) -> WindowId { ID }
    fn scale_factor(&self) -> f64 { self.shared.picture().factor }
    fn request_redraw(&self) { self.shared.redraw.store(true, Ordering::Relaxed); }
    fn pre_present_notify(&self) {}
    fn reset_dead_keys(&self) {}
    fn surface_position(&self) -> PhysicalPosition<i32> { (0, 0).into() }
    fn outer_position(&self) -> Result<PhysicalPosition<i32>, RequestError> { no("a wallpaper has no position") }
    fn set_outer_position(&self, _: Position) {}
    fn surface_size(&self) -> PhysicalSize<u32> { self.shared.picture().size.into() }
    fn request_surface_size(&self, _: Size) -> Option<PhysicalSize<u32>> { Some(self.surface_size()) }
    fn outer_size(&self) -> PhysicalSize<u32> { self.surface_size() }
    fn safe_area(&self) -> PhysicalInsets<u32> { PhysicalInsets::new(0, 0, 0, 0) }
    fn set_min_surface_size(&self, _: Option<Size>) {}
    fn set_max_surface_size(&self, _: Option<Size>) {}
    fn surface_resize_increments(&self) -> Option<PhysicalSize<u32>> { None }
    fn set_surface_resize_increments(&self, _: Option<Size>) {}
    fn set_title(&self, _: &str) {}
    fn set_transparent(&self, _: bool) {}
    fn set_blur(&self, _: bool) {}
    fn set_visible(&self, _: bool) {}
    fn is_visible(&self) -> Option<bool> { None }
    fn set_resizable(&self, _: bool) {}
    fn is_resizable(&self) -> bool { false }
    fn set_enabled_buttons(&self, _: WindowButtons) {}
    fn enabled_buttons(&self) -> WindowButtons { WindowButtons::empty() }
    fn set_minimized(&self, _: bool) {}
    fn is_minimized(&self) -> Option<bool> { None }
    fn set_maximized(&self, _: bool) {}
    fn is_maximized(&self) -> bool { false }
    fn set_fullscreen(&self, _: Option<Fullscreen>) {}
    fn fullscreen(&self) -> Option<Fullscreen> { None }
    fn set_decorations(&self, _: bool) {}
    fn is_decorated(&self) -> bool { false }
    fn set_window_level(&self, _: WindowLevel) {}
    fn set_window_icon(&self, _: Option<winit::icon::Icon>) {}
    fn request_ime_update(&self, _: ImeRequest) -> Result<(), ImeRequestError> { Err(ImeRequestError::NotSupported) }
    fn ime_capabilities(&self) -> Option<ImeCapabilities> { None }
    fn focus_window(&self) {}
    fn has_focus(&self) -> bool { false }
    fn request_user_attention(&self, _: Option<UserAttentionType>) {}
    fn set_theme(&self, _: Option<Theme>) {}
    fn theme(&self) -> Option<Theme> { None }
    fn set_content_protected(&self, _: bool) {}
    fn title(&self) -> String { String::new() }
    fn set_cursor(&self, _: Cursor) {}
    fn set_cursor_position(&self, _: Position) -> Result<(), RequestError> { no("a wallpaper can't move the pointer") }
    fn set_cursor_grab(&self, _: CursorGrabMode) -> Result<(), RequestError> { no("a wallpaper can't hold the pointer") }
    fn set_cursor_visible(&self, _: bool) {}
    fn drag_window(&self) -> Result<(), RequestError> { no("a wallpaper can't be dragged") }
    fn drag_resize_window(&self, _: ResizeDirection) -> Result<(), RequestError> { no("a wallpaper can't be resized") }
    fn show_window_menu(&self, _: Position) {}
    fn set_cursor_hittest(&self, _: bool) -> Result<(), RequestError> { Ok(()) }
    fn current_monitor(&self) -> Option<MonitorHandle> { None }
    fn available_monitors(&self) -> Box<dyn Iterator<Item = MonitorHandle>> { Box::new(std::iter::empty()) }
    fn primary_monitor(&self) -> Option<MonitorHandle> { None }
    fn rwh_06_display_handle(&self) -> &dyn rwh::HasDisplayHandle { &self.surface.display }
    fn rwh_06_window_handle(&self) -> &dyn rwh::HasWindowHandle { &*self.surface }
}

/// The loop is never asked to wake from another thread: nothing in the app makes a proxy.
#[derive(Debug)]
struct NoWake;
impl EventLoopProxyProvider for NoWake {
    fn wake_up(&self) {}
}

#[derive(Debug)]
pub(super) struct Loop {
    pub shared: Arc<Shared>,
    pub display: Display,
    /// The surface the next window asked for gets.
    pub next: RefCell<Option<Arc<Surface>>>,
    pub flow: Cell<ControlFlow>,
    pub exit: Cell<bool>,
}

impl ActiveEventLoop for Loop {
    fn create_proxy(&self) -> EventLoopProxy { EventLoopProxy::new(Arc::new(NoWake)) }
    fn create_window(&self, _: WindowAttributes) -> Result<Box<dyn Window>, CreateWindowError> {
        // The game's own window is the first asked for; its extra windows get none.
        match self.next.take() {
            Some(surface) => Ok(Box::new(Wallpaper { shared: self.shared.clone(), surface })),
            None => Err(CreateWindowError::DialogNotSupported),
        }
    }
    fn create_custom_cursor(&self, _: CustomCursorSource) -> Result<CustomCursor, CustomCursorError> { Err(CustomCursorError::NotSupported) }
    fn available_monitors(&self) -> Box<dyn Iterator<Item = MonitorHandle>> { Box::new(std::iter::empty()) }
    fn primary_monitor(&self) -> Option<MonitorHandle> { None }
    fn listen_device_events(&self, _: DeviceEvents) {}
    fn system_theme(&self) -> Option<Theme> { None }
    fn set_control_flow(&self, f: ControlFlow) { self.flow.set(f); }
    fn control_flow(&self) -> ControlFlow { self.flow.get() }
    fn exit(&self) { self.exit.set(true); }
    fn exiting(&self) -> bool { self.exit.get() }
    fn owned_display_handle(&self) -> OwnedDisplayHandle { OwnedDisplayHandle::new(Arc::new(self.display.clone())) }
    fn rwh_06_handle(&self) -> &dyn rwh::HasDisplayHandle { &self.display }
}
