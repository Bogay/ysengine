//! The desktop platform (crates/gay-desktop): windows, audio, gamepads, dialogs, clipboard, notifications and crashes.
//!
//! The crate root re-exports the modules defined here or in other crates (not gay_core's, which are named
//! `gay_core::<module>`), so the rest of the engine names them `crate::<module>`.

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
pub(crate) use gay_desktop::os;
