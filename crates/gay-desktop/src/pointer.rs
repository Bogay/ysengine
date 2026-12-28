//! What winit's pointer events mean to a game. winit tells of a mouse, a pen
//! and each finger with the same four events (`PointerEntered`, `PointerMoved`,
//! `PointerButton`, `PointerLeft`); the input model (crates/gay-core/src/input.rs)
//! has a mouse and touches. A pen is a mouse here: its tip is the left button,
//! its barrel button the right one.

use crate::keys::mouse_button_name;
use winit::dpi::PhysicalPosition;
use winit::event::{ButtonSource, ElementState, PointerKind, PointerSource, WindowEvent};

/// A pointer event, for the input model. Positions are the window's, in pixels.
#[derive(Debug, Clone, PartialEq)]
pub enum Pointer {
    /// The mouse is here now. Coming into the window counts: winit sends no move after it.
    Moved(PhysicalPosition<f64>),
    /// The mouse left the window.
    Left,
    /// A mouse button (its name for games) went down or came up.
    Button(&'static str, bool),
    /// A finger's `Input::touch`: its phase is `start`, `move` or `end`.
    Touch { id: u64, phase: &'static str, at: PhysicalPosition<f64> },
    /// A finger is gone. After an `end` it says nothing new; without one the
    /// system took the touch away.
    TouchGone(u64),
}

/// Read a window event as a pointer event: None for any other event, a button
/// games have no name for, and a finger's `PointerEntered` (its press follows).
pub fn pointer(e: &WindowEvent) -> Option<Pointer> {
    Some(match e {
        WindowEvent::PointerMoved { position, source: PointerSource::Touch { finger_id, .. }, .. } => {
            Pointer::Touch { id: finger_id.into_raw() as u64, phase: "move", at: *position }
        }
        WindowEvent::PointerEntered { kind: PointerKind::Touch(_), .. } => return None,
        WindowEvent::PointerMoved { position, .. } | WindowEvent::PointerEntered { position, .. } => Pointer::Moved(*position),
        WindowEvent::PointerLeft { kind: PointerKind::Touch(id), .. } => Pointer::TouchGone(id.into_raw() as u64),
        WindowEvent::PointerLeft { .. } => Pointer::Left,
        WindowEvent::PointerButton { state, position, button: ButtonSource::Touch { finger_id, .. }, .. } => {
            let phase = if *state == ElementState::Pressed { "start" } else { "end" };
            Pointer::Touch { id: finger_id.into_raw() as u64, phase, at: *position }
        }
        WindowEvent::PointerButton { state, button, .. } => {
            Pointer::Button(mouse_button_name(button.clone().mouse_button()?)?, *state == ElementState::Pressed)
        }
        _ => return None,
    })
}

/// Whether the event is only the pointer moving over the window (not a
/// finger), which by itself asks for no frame.
pub fn only_moves(e: &WindowEvent) -> bool {
    match e {
        WindowEvent::PointerMoved { source, .. } => !matches!(source, PointerSource::Touch { .. }),
        WindowEvent::DragPosition { .. } => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::event::{FingerId, MouseButton, TabletToolButton, TabletToolData, TabletToolKind};

    const AT: PhysicalPosition<f64> = PhysicalPosition::new(3.0, 4.0);

    fn moved(source: PointerSource) -> WindowEvent {
        WindowEvent::PointerMoved { device_id: None, position: AT, primary: true, source }
    }

    fn button(state: ElementState, button: ButtonSource) -> WindowEvent {
        WindowEvent::PointerButton { device_id: None, state, position: AT, primary: true, button, is_macos_activation_click: false }
    }

    fn entered(kind: PointerKind) -> WindowEvent {
        WindowEvent::PointerEntered { device_id: None, position: AT, primary: true, kind }
    }

    fn left(kind: PointerKind) -> WindowEvent {
        WindowEvent::PointerLeft { device_id: None, position: None, primary: true, kind }
    }

    #[test]
    fn a_mouse() {
        assert_eq!(pointer(&entered(PointerKind::Mouse)), Some(Pointer::Moved(AT)));
        assert_eq!(pointer(&moved(PointerSource::Mouse)), Some(Pointer::Moved(AT)));
        assert_eq!(pointer(&button(ElementState::Pressed, MouseButton::Right.into())), Some(Pointer::Button("mouse-right", true)));
        assert_eq!(pointer(&button(ElementState::Released, MouseButton::Back.into())), Some(Pointer::Button("mouse-back", false)));
        assert_eq!(pointer(&button(ElementState::Pressed, MouseButton::Button9.into())), None);
        assert_eq!(pointer(&left(PointerKind::Mouse)), Some(Pointer::Left));
        assert_eq!(pointer(&WindowEvent::CloseRequested), None);
    }

    #[test]
    fn a_finger_never_moves_or_leaves_as_the_mouse() {
        let finger_id = FingerId::from_raw(7);
        let touch = |phase| Some(Pointer::Touch { id: 7, phase, at: AT });
        assert_eq!(pointer(&entered(PointerKind::Touch(finger_id))), None);
        assert_eq!(pointer(&button(ElementState::Pressed, ButtonSource::Touch { finger_id, force: None })), touch("start"));
        assert_eq!(pointer(&moved(PointerSource::Touch { finger_id, force: None })), touch("move"));
        assert_eq!(pointer(&button(ElementState::Released, ButtonSource::Touch { finger_id, force: None })), touch("end"));
        assert_eq!(pointer(&left(PointerKind::Touch(finger_id))), Some(Pointer::TouchGone(7)));
    }

    #[test]
    fn a_pen_is_a_mouse() {
        let (kind, data) = (TabletToolKind::Pen, TabletToolData::default());
        assert_eq!(pointer(&moved(PointerSource::TabletTool { kind, data: data.clone() })), Some(Pointer::Moved(AT)));
        let press = |b| pointer(&button(ElementState::Pressed, ButtonSource::TabletTool { kind, button: b, data: data.clone() }));
        assert_eq!(press(TabletToolButton::Contact), Some(Pointer::Button("mouse-left", true)));
        assert_eq!(press(TabletToolButton::Barrel), Some(Pointer::Button("mouse-right", true)));
    }

    #[test]
    fn a_moving_finger_asks_for_a_frame_and_the_mouse_does_not() {
        assert!(only_moves(&moved(PointerSource::Mouse)));
        assert!(!only_moves(&moved(PointerSource::Touch { finger_id: FingerId::from_raw(1), force: None })));
        assert!(!only_moves(&entered(PointerKind::Mouse)));
        assert!(!only_moves(&WindowEvent::RedrawRequested));
    }
}
