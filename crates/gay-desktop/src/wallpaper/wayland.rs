//! What the compositor tells the wallpaper: sizes, screens, frames asked for and the mouse.

use smithay_client_toolkit as sctk;
use sctk::compositor::CompositorHandler;
use sctk::output::{OutputHandler, OutputState};
use sctk::reexports::client::protocol::{wl_output, wl_pointer, wl_seat, wl_surface};
use sctk::reexports::client::backend::ObjectId;
use sctk::reexports::client::{Connection, Dispatch, Proxy, QueueHandle};
use sctk::reexports::protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use sctk::reexports::protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{self, WpFractionalScaleV1};
use sctk::reexports::protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use sctk::registry::{ProvidesRegistryState, RegistryState};
use sctk::reexports::protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1};
use sctk::seat::pointer::cursor_shape::CursorShapeManager;
use sctk::seat::pointer::{AxisScroll, PointerEvent, PointerEventKind, PointerHandler};
use sctk::reexports::protocols::wp::relative_pointer::zv1::client::zwp_relative_pointer_v1::ZwpRelativePointerV1;
use sctk::seat::relative_pointer::{RelativeMotionEvent, RelativePointerHandler, RelativePointerState};
use sctk::seat::{Capability, SeatHandler, SeatState};
use sctk::shell::WaylandSurface;
use sctk::shell::wlr_layer::{LayerShellHandler, LayerSurface, LayerSurfaceConfigure};
use std::collections::HashSet;
use std::time::Instant;
use winit::dpi::PhysicalPosition;
use winit::event::{ButtonSource, ElementState, MouseButton, MouseScrollDelta, PointerKind, PointerSource, TouchPhase, WindowEvent};

/// Which part of the picture shows, for a game that keeps its shape: the edges that don't fit are cut.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Cut {
    /// The picture's size in pixels.
    pub picture: (u32, u32),
    /// The part shown, in its pixels: x, y, width, height.
    pub shown: (f64, f64, f64, f64),
}

impl Cut {
    /// For a screen of `size` logical pixels with `factor` picture pixels each, and a game whose
    /// width over height is `cover` (None: it takes the screen's shape).
    pub fn of(size: (u32, u32), factor: f64, cover: Option<f64>) -> Cut {
        let (w, h) = ((f64::from(size.0) * factor).round().max(1.0), (f64::from(size.1) * factor).round().max(1.0));
        let (pw, ph) = match cover {
            Some(a) if a > w / h => ((h * a).round(), h),
            Some(a) => (w, (w / a).round().max(h)),
            None => (w, h),
        };
        Cut { picture: (pw as u32, ph as u32), shown: (((pw - w) / 2.0).floor(), ((ph - h) / 2.0).floor(), w, h) }
    }

    /// The picture's pixel at a place on a screen of `size`.
    pub fn at(&self, (x, y): (f64, f64), size: (u32, u32)) -> PhysicalPosition<f64> {
        let (sx, sy, w, h) = self.shown;
        PhysicalPosition::new(sx + x * w / f64::from(size.0.max(1)), sy + y * h / f64::from(size.1.max(1)))
    }
}

pub(super) struct State {
    pub registry: RegistryState,
    pub outputs: OutputState,
    pub seats: SeatState,
    pub pointer: Option<wl_pointer::WlPointer>,
    /// The cursor over the surface is the surface's to set.
    pub shapes: Option<CursorShapeManager>,
    pub shape: Option<WpCursorShapeDeviceV1>,
    /// How far the mouse went while its button is held, since last asked.
    pub relative: RelativePointerState,
    pub moves: Option<ZwpRelativePointerV1>,
    pub moved: (f64, f64),
    /// Where the mouse is on the surface, and whether its left button is held.
    pub mouse: Option<((f64, f64), bool)>,
    /// The surface in use: a late event of one before it is not its own.
    pub surface: Option<wl_surface::WlSurface>,
    /// The screen's size in logical pixels, once the compositor told it.
    pub size: Option<(u32, u32)>,
    /// Size or scale changed since the picture was last fitted.
    pub resized: bool,
    /// The screen's scale: the whole number every compositor tells, and the exact one.
    pub whole: i32,
    pub exact: Option<f64>,
    /// The compositor took the surface away (its screen is gone).
    pub closed: bool,
    /// Since when a frame callback is awaited.
    pub asked: Option<Instant>,
    /// The screen it is on.
    pub output: Option<wl_output::WlOutput>,
    /// A screen changed its size, place or scale.
    pub screens: bool,
    /// The windows over it, where the desktop tells (cosmic.rs).
    pub over: HashSet<ObjectId>,
    pub events: Vec<WindowEvent>,
    pub cut: Cut,
}

impl State {
    /// Forget the last surface, before a new one.
    pub fn renew(&mut self, surface: Option<wl_surface::WlSurface>) {
        self.surface = surface;
        (self.size, self.asked, self.exact) = (None, None, None);
        (self.resized, self.closed, self.whole) = (false, false, 1);
        self.output = None;
        self.mouse = None;
        self.over.clear();
        self.events.clear();
    }

    fn is_mine(&self, s: &wl_surface::WlSurface) -> bool {
        self.surface.as_ref() == Some(s)
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, f: i32) {
        if self.is_mine(s) {
            self.resized |= f != self.whole;
            self.whole = f;
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, _: u32) {
        if self.is_mine(s) {
            self.asked = None;
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, o: &wl_output::WlOutput) {
        if self.is_mine(s) {
            (self.output, self.screens) = (Some(o.clone()), true);
        }
    }
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState { &mut self.outputs }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) { self.screens = true; }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, l: &LayerSurface) {
        self.closed |= self.is_mine(l.wl_surface());
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, l: &LayerSurface, c: LayerSurfaceConfigure, _: u32) {
        if !self.is_mine(l.wl_surface()) {
            return;
        }
        let new = Some((c.new_size.0.max(1), c.new_size.1.max(1)));
        self.resized |= self.size != new;
        self.size = new;
    }
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState { &mut self.seats }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, c: Capability) {
        if c == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
            self.shape = self.pointer.as_ref().zip(self.shapes.as_ref()).map(|(p, s)| s.get_shape_device(p, qh));
            self.moves = self.pointer.as_ref().and_then(|p| self.relative.get_relative_pointer(p, qh).ok());
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, c: Capability) {
        if c == Capability::Pointer && let Some(p) = self.pointer.take() {
            if let Some(s) = self.shape.take() {
                s.destroy();
            }
            if let Some(m) = self.moves.take() {
                m.destroy();
            }
            p.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

/// The button of a Linux input code; None for one that games don't get.
fn mouse_button(code: u32) -> Option<MouseButton> {
    Some(match code {
        0x110 => MouseButton::Left,
        0x111 => MouseButton::Right,
        0x112 => MouseButton::Middle,
        0x113 | 0x116 => MouseButton::Back,
        0x114 | 0x115 => MouseButton::Forward,
        _ => return None,
    })
}

/// A wheel's notches in lines, as in a window, and a touchpad's way in pixels.
fn scrolled(x: &AxisScroll, y: &AxisScroll) -> MouseScrollDelta {
    let notches = |a: &AxisScroll| if a.value120 != 0 { a.value120 as f32 / 120.0 } else { a.discrete as f32 };
    let (nx, ny) = (notches(x), notches(y));
    if nx != 0.0 || ny != 0.0 {
        MouseScrollDelta::LineDelta(-nx, -ny)
    } else {
        MouseScrollDelta::PixelDelta(PhysicalPosition::new(-x.absolute, -y.absolute))
    }
}

impl PointerHandler for State {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for e in events.iter().filter(|e| self.surface.as_ref() == Some(&e.surface)).cloned().collect::<Vec<_>>() {
            let held = self.mouse.is_some_and(|m| m.1);
            self.mouse = match e.kind {
                // Dragged fast, the mouse leaves the window behind for a moment.
                PointerEventKind::Leave { .. } if !held => None,
                PointerEventKind::Press { button: 0x110, .. } => Some((e.position, true)),
                PointerEventKind::Release { button: 0x110, .. } => Some((e.position, false)),
                _ => Some((e.position, held)),
            };
            if let (PointerEventKind::Enter { serial }, Some(s)) = (&e.kind, &self.shape) {
                s.set_shape(*serial, Shape::Default);
            }
            let position = self.cut.at(e.position, self.size.unwrap_or((1, 1)));
            let button = |b, state| {
                let button = ButtonSource::Mouse(mouse_button(b)?);
                Some(WindowEvent::PointerButton { device_id: None, state, position, primary: true, button, is_macos_activation_click: false })
            };
            let event = match e.kind {
                PointerEventKind::Enter { .. } => Some(WindowEvent::PointerEntered { device_id: None, position, primary: true, kind: PointerKind::Mouse }),
                PointerEventKind::Leave { .. } => Some(WindowEvent::PointerLeft { device_id: None, position: Some(position), primary: true, kind: PointerKind::Mouse }),
                PointerEventKind::Motion { .. } => Some(WindowEvent::PointerMoved { device_id: None, position, primary: true, source: PointerSource::Mouse }),
                PointerEventKind::Press { button: b, .. } => button(b, ElementState::Pressed),
                PointerEventKind::Release { button: b, .. } => button(b, ElementState::Released),
                PointerEventKind::Axis { horizontal, vertical, .. } => Some(WindowEvent::MouseWheel {
                    device_id: None,
                    delta: scrolled(&horizontal, &vertical),
                    phase: TouchPhase::Moved,
                    source: winit::event::ScrollSource::Unknown,
                }),
            };
            self.events.extend(event);
        }
    }
}

impl RelativePointerHandler for State {
    fn relative_pointer_motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &ZwpRelativePointerV1, _: &wl_pointer::WlPointer, e: RelativeMotionEvent) {
        if self.mouse.is_some_and(|m| m.1) {
            self.moved = (self.moved.0 + e.delta.0, self.moved.1 + e.delta.1);
        }
    }
}

impl Dispatch<WpViewporter, ()> for State {
    fn event(_: &mut Self, _: &WpViewporter, _: <WpViewporter as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<WpViewport, ()> for State {
    fn event(_: &mut Self, _: &WpViewport, _: <WpViewport as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WpFractionalScaleManagerV1, ()> for State {
    fn event(_: &mut Self, _: &WpFractionalScaleManagerV1, _: <WpFractionalScaleManagerV1 as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<WpFractionalScaleV1, wl_surface::WlSurface> for State {
    fn event(st: &mut Self, _: &WpFractionalScaleV1, e: wp_fractional_scale_v1::Event, of: &wl_surface::WlSurface, _: &Connection, _: &QueueHandle<Self>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = e && st.is_mine(of) {
            // The protocol counts in 120ths.
            let f = Some(f64::from(scale.max(1)) / 120.0);
            st.resized |= f != st.exact;
            st.exact = f;
        }
    }
}

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState { &mut self.registry }
    sctk::registry_handlers![OutputState, SeatState];
}
sctk::delegate_registry!(State);
sctk::delegate_dispatch2!(State);

#[cfg(test)]
mod tests {
    use super::{AxisScroll, Cut, MouseButton, MouseScrollDelta, mouse_button, scrolled};

    #[test]
    fn a_game_that_keeps_its_shape_covers_the_screen() {
        // The screen's own shape: all of it shows.
        assert_eq!(Cut::of((1920, 1080), 1.0, None), Cut { picture: (1920, 1080), shown: (0.0, 0.0, 1920.0, 1080.0) });
        assert_eq!(Cut::of((1920, 1080), 1.0, Some(16.0 / 9.0)).picture, (1920, 1080));
        // A 4:3 game is cut at the top and bottom, a wide one at the sides.
        assert_eq!(Cut::of((1600, 900), 1.0, Some(4.0 / 3.0)), Cut { picture: (1600, 1200), shown: (0.0, 150.0, 1600.0, 900.0) });
        assert_eq!(Cut::of((1000, 1000), 1.0, Some(2.0)), Cut { picture: (2000, 1000), shown: (500.0, 0.0, 1000.0, 1000.0) });
        // A screen scaled 1.5 times with a picture of half the size.
        assert_eq!(Cut::of((1280, 720), 0.75, None).picture, (960, 540));
    }

    #[test]
    fn the_part_shown_stays_inside_the_picture() {
        for (w, h) in [(1, 1), (1366, 768), (1707, 1067), (2561, 1441), (900, 1600)] {
            for factor in [0.1, 0.33, 1.0, 1.25, 1.5, 2.0] {
                for cover in [None, Some(0.5), Some(1.0), Some(4.0 / 3.0), Some(1.7777), Some(16.0 / 9.0), Some(3.0)] {
                    let c = Cut::of((w, h), factor, cover);
                    let (x, y, sw, sh) = c.shown;
                    assert!(x >= 0.0 && y >= 0.0 && x + sw <= f64::from(c.picture.0) && y + sh <= f64::from(c.picture.1), "{w}x{h} {factor} {cover:?}: {c:?}");
                }
            }
        }
    }

    #[test]
    fn the_mouse_is_where_it_points_in_the_cut_picture() {
        let c = Cut::of((1600, 900), 0.5, Some(4.0 / 3.0));
        assert_eq!(c.at((0.0, 0.0), (1600, 900)), (0.0, 75.0).into());
        assert_eq!(c.at((1600.0, 900.0), (1600, 900)), (800.0, 525.0).into());
    }

    #[test]
    fn the_wheel_and_the_side_buttons_are_as_in_a_window() {
        let none = AxisScroll::default();
        let notch = AxisScroll { absolute: 15.0, value120: 120, ..none };
        assert_eq!(scrolled(&none, &notch), MouseScrollDelta::LineDelta(0.0, -1.0));
        assert_eq!(scrolled(&none, &AxisScroll { absolute: 15.0, discrete: 1, ..none }), MouseScrollDelta::LineDelta(0.0, -1.0));
        assert_eq!(scrolled(&none, &AxisScroll { absolute: 7.0, ..none }), MouseScrollDelta::PixelDelta((0.0, -7.0).into()));
        assert_eq!([0x110, 0x113, 0x114, 0x11f].map(mouse_button), [Some(MouseButton::Left), Some(MouseButton::Back), Some(MouseButton::Forward), None]);
    }
}
