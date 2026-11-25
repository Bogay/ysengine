//! The desktop's names for winit's keys, mouse buttons and cursors: the
//! window side of the input model (src/input.rs, which the game core uses
//! on every platform).

use winit::event::MouseButton;
use winit::keyboard::KeyCode;
use winit::window::CursorIcon;

/// The cursor shapes of the `cursor` effect (CSS cursor names).
pub fn cursor_icon(name: &str) -> Option<CursorIcon> {
    Some(match name {
        "default" => CursorIcon::Default,
        "pointer" => CursorIcon::Pointer,
        "text" => CursorIcon::Text,
        "move" => CursorIcon::Move,
        "grab" => CursorIcon::Grab,
        "grabbing" => CursorIcon::Grabbing,
        "crosshair" => CursorIcon::Crosshair,
        "ew-resize" => CursorIcon::EwResize,
        "ns-resize" => CursorIcon::NsResize,
        "not-allowed" => CursorIcon::NotAllowed,
        _ => return None,
    })
}

pub fn mouse_button_name(b: MouseButton) -> Option<&'static str> {
    Some(match b {
        MouseButton::Left => "mouse-left",
        MouseButton::Right => "mouse-right",
        MouseButton::Middle => "mouse-middle",
        MouseButton::Back => "mouse-back",
        MouseButton::Forward => "mouse-forward",
        MouseButton::Other(_) => return None,
    })
}

pub fn key_name(code: KeyCode) -> Option<String> {
    use KeyCode::*;
    let s = match code {
        ArrowLeft => "left",
        ArrowRight => "right",
        ArrowUp => "up",
        ArrowDown => "down",
        Space => "space",
        Enter | NumpadEnter => "enter",
        Escape => "escape",
        Tab => "tab",
        Backspace => "backspace",
        Delete => "delete",
        Home => "home",
        End => "end",
        ShiftLeft | ShiftRight => "shift",
        ControlLeft | ControlRight => "ctrl",
        AltLeft | AltRight => "alt",
        _ => {
            let dbg = format!("{code:?}");
            if let Some(k) = dbg.strip_prefix("Key") {
                return Some(k.to_lowercase());
            }
            if let Some(d) = dbg.strip_prefix("Digit") {
                return Some(d.to_string());
            }
            return None;
        }
    };
    Some(s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_names() {
        for n in ["default", "pointer", "text", "move", "grab", "grabbing", "crosshair", "ew-resize", "ns-resize", "not-allowed"] {
            assert!(cursor_icon(n).is_some(), "{n}");
        }
        assert!(cursor_icon("wait").is_none());
    }
}
