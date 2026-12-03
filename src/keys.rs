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
        PageUp => "pageup",
        PageDown => "pagedown",
        Insert => "insert",
        F1 => "f1",
        F2 => "f2",
        F3 => "f3",
        F4 => "f4",
        F5 => "f5",
        F6 => "f6",
        F7 => "f7",
        F8 => "f8",
        F9 => "f9",
        F10 => "f10",
        F11 => "f11",
        F12 => "f12",
        Comma => ",",
        Period => ".",
        Slash => "/",
        Minus => "-",
        Equal => "=",
        BracketLeft => "[",
        BracketRight => "]",
        Semicolon => ";",
        Quote => "'",
        Backquote => "`",
        Backslash => "\\",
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
        for n in [
            "default",
            "pointer",
            "text",
            "move",
            "grab",
            "grabbing",
            "crosshair",
            "ew-resize",
            "ns-resize",
            "not-allowed",
        ] {
            assert!(cursor_icon(n).is_some(), "{n}");
        }
        assert!(cursor_icon("wait").is_none());
    }

    #[test]
    fn key_names() {
        use KeyCode::*;
        for (code, name) in [
            (F3, "f3"),
            (F5, "f5"),
            (F12, "f12"),
            (PageUp, "pageup"),
            (PageDown, "pagedown"),
            (Home, "home"),
            (End, "end"),
            (Insert, "insert"),
            (Delete, "delete"),
            (Comma, ","),
            (Period, "."),
            (Slash, "/"),
            (Minus, "-"),
            (Equal, "="),
            (BracketLeft, "["),
            (BracketRight, "]"),
            (Semicolon, ";"),
            (Quote, "'"),
            (Backquote, "`"),
            (Backslash, "\\"),
            (KeyA, "a"),
            (Digit7, "7"),
        ] {
            assert_eq!(key_name(code).as_deref(), Some(name), "{code:?}");
        }
        assert!(key_name(CapsLock).is_none());
    }
}
