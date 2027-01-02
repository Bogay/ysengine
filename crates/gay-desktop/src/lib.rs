//! GAY Engine on the desktop: what owns an OS handle. Windows' looks and
//! cursors, the multi-window desk, audio, gamepads, keys, file dialogs, the
//! clipboard, notifications, crash reports, system fonts, the keychain and
//! process sources. [`os::Desktop`] puts them behind the core's
//! `Platform` (crates/gay-core/src/platform.rs); the binary (crates/gay)
//! drives them from its window and event loop.

pub mod audio;
#[cfg(feature = "audio")]
pub mod audio_bus;
pub mod audio_record;
#[cfg(feature = "audio")]
pub mod audio_source;
pub mod clipboard;
pub mod crash;
pub mod desk;
pub mod file_dialogs;
pub mod gamepad;
pub mod keys;
pub mod pointer;
pub mod notify_os;
pub mod opener;
pub mod os;
pub mod process_source;
pub mod screen_keyboard;
pub mod secrets;
pub mod sysfont;
#[cfg(target_os = "linux")]
pub mod wallpaper;
pub mod windowfx;

// The core's modules and the engine's other crates, by the names these files use.
use gay_core::{dialogs, files, fs_check, game, input, notify, packs, platform, save, window_looks};
use gay_formats::{audio_rules, load, load_media, plugin_manifest};
use gay_http as http;
use gay_render::{fonts, gpu};
