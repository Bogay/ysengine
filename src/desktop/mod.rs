//! The desktop platform: windows, audio, gamepads, dialogs, clipboard, notifications and crashes.
//!
//! The crate root re-exports each module here, so the rest of the engine names them
//! `crate::<module>` as before; other crates include some of these files with `#[path]`.

pub(crate) mod window_looks;
pub(crate) mod windowfx;
pub(crate) mod desk;
pub(crate) mod dialogs;
pub(crate) mod clipboard;
pub(crate) mod opener;
pub(crate) mod screen_keyboard;
pub(crate) mod gamepad;
pub(crate) mod notify;
pub(crate) mod keys;
pub(crate) mod audio;
// Shared with web/engine, which uses the parts the desktop doesn't (to_json, mute, ...).
#[allow(dead_code)]
pub(crate) mod audio_rules;
pub(crate) mod crash;
pub(crate) mod platform;
