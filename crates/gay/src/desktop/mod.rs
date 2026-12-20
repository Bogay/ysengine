//! The desktop platform: windows, audio, gamepads, dialogs, clipboard, notifications and crashes.
//!
//! The crate root re-exports each module here, so the rest of the engine names them
//! `crate::<module>` as before; other crates include some of these files with `#[path]`.

pub(crate) use gay_core::window_looks;
pub(crate) mod windowfx;
pub(crate) mod desk;
pub(crate) mod file_dialogs;
pub(crate) mod clipboard;
pub(crate) mod opener;
pub(crate) mod screen_keyboard;
pub(crate) mod gamepad;
pub(crate) mod notify_os;
pub(crate) mod keys;
pub(crate) mod audio;
pub(crate) mod crash;
pub(crate) use gay_core::platform;
pub(crate) mod os;
