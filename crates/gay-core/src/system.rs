//! What a bug report says of the machine and the run, which a game reads as
//! the engine files `engine://system.yaml` ([`info`]) and `engine://log.txt`
//! (the last of [`crate::notes`]). Neither names the player, the computer or
//! a folder of theirs. A sandboxed game reads them only with `--allow
//! capture` (fs_check.rs). In the browser the page gives both (web/report.js).

use serde_json::{json, Value};
use std::sync::Mutex;

pub use crate::fs_check::{LOG_FILE, SYSTEM_FILE};

/// What only the shell knows: the GPU, once there is a renderer, and the
/// window's size in pixels.
#[derive(Default)]
struct Shell {
    gpu: Option<Value>,
    window: Option<(u32, u32)>,
}

static SHELL: Mutex<Shell> = Mutex::new(Shell { gpu: None, window: None });

/// The window's renderer runs on this GPU: its name, driver and backend
/// (`Vulkan`, `Metal`, `Dx12`, `Gl`).
pub fn set_gpu(name: &str, driver: &str, backend: &str) {
    let gpu = json!({ "name": name, "driver": driver, "backend": backend });
    SHELL.lock().unwrap_or_else(|e| e.into_inner()).gpu = Some(gpu);
}

/// The window is this many pixels large.
pub fn set_window(size: (u32, u32)) {
    SHELL.lock().unwrap_or_else(|e| e.into_inner()).window = Some(size);
}

/// The engine's version, the operating system and architecture, the GPU
/// (nil without a window), the window's size in pixels (nil without one) and
/// the player's language.
pub fn info() -> Value {
    let shell = SHELL.lock().unwrap_or_else(|e| e.into_inner());
    json!({
        "engine": crate::version::VERSION,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "gpu": shell.gpu,
        "window": shell.window.map(|(w, h)| json!([w, h])),
        "language": crate::game::player_locales().first(),
    })
}

/// The text of `engine://system.yaml` or `engine://log.txt`, as they are
/// now; None for another engine file.
pub fn engine_file(path: &str) -> Option<String> {
    match path {
        SYSTEM_FILE => Some(crate::yaml_out::to_yaml(&info())),
        LOG_FILE => Some(crate::notes::log_text()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_file_has_the_machine_and_no_names() {
        set_gpu("Test GPU", "1.2", "Vulkan");
        set_window((800, 600));
        let v = info();
        assert_eq!((v["gpu"]["name"].as_str(), &v["window"]), (Some("Test GPU"), &json!([800, 600])));
        assert_eq!((v["engine"].as_str(), v["os"].as_str()), (Some(crate::version::VERSION), Some(std::env::consts::OS)));
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["arch", "engine", "gpu", "language", "os", "window"]);
        assert!(engine_file(SYSTEM_FILE).unwrap().contains("name: Test GPU"));
        assert!(engine_file("engine://notices.yaml").is_none());
    }
}
