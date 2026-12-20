//! The desktop platform (crates/gay-desktop): windows, audio, gamepads, dialogs, clipboard, notifications and crashes.
//!
//! The crate root re-exports each module here, so the rest of the engine names them
//! `crate::<module>` as before; other crates include some of these files with `#[path]`.

pub(crate) use gay_core::window_looks;
pub(crate) use gay_desktop::windowfx;
pub(crate) use gay_desktop::desk;
pub(crate) use gay_desktop::file_dialogs;
pub(crate) use gay_desktop::clipboard;
pub(crate) use gay_desktop::opener;
pub(crate) use gay_desktop::screen_keyboard;
pub(crate) use gay_desktop::gamepad;
pub(crate) use gay_desktop::notify_os;
pub(crate) use gay_desktop::keys;
pub(crate) use gay_desktop::audio;
pub(crate) use gay_desktop::crash;
pub(crate) use gay_core::platform;
pub(crate) use gay_desktop::os;
