//! When the game stands still though the compositor asks for frames: a window is over the wallpaper,
//! or the computer runs on its battery.

use super::hyprland::Hyprland;
use std::os::fd::BorrowedFd;
use std::path::Path;
use std::time::{Duration, Instant};

/// How often the battery is looked at.
pub(super) const LOOK: Duration = Duration::from_secs(5);
/// Hyprland's events come in bursts (a window opening sends several): it is asked once after each.
const SETTLE: Duration = Duration::from_millis(100);

pub(super) struct Rest {
    /// `--always`: never.
    never: bool,
    hyprland: Option<Hyprland>,
    /// Ask Hyprland then.
    ask_at: Option<Instant>,
    window: bool,
    battery: bool,
    looked: Option<Instant>,
}

impl Rest {
    pub fn new(never: bool) -> Rest {
        let hyprland = if never { None } else { Hyprland::open() };
        Rest { never, hyprland, ask_at: Some(Instant::now()), window: false, battery: false, looked: None }
    }

    /// The wallpaper is on another screen now.
    pub fn moved(&mut self) {
        self.ask_at = Some(Instant::now());
    }

    /// Readable when [`Rest::now`] may have a new answer.
    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        self.hyprland.as_ref().map(Hyprland::fd)
    }

    /// Whether to stand still on `screen`, and when to ask again at the latest. `over`: the desktop
    /// said itself that a window is over the wallpaper.
    pub fn now(&mut self, screen: Option<&str>, over: bool) -> (bool, Option<Instant>) {
        if self.never {
            return (false, None);
        }
        let now = Instant::now();
        if self.looked.is_none_or(|t| now >= t + LOOK) {
            self.looked = Some(now);
            self.battery = on_battery(Path::new("/sys/class/power_supply"));
        }
        match self.hyprland.as_mut().map(Hyprland::changed) {
            Some(Some(true)) => self.ask_at = self.ask_at.or(Some(now + SETTLE)),
            // Gone: play rather than stand still for good.
            Some(None) => (self.hyprland, self.window) = (None, false),
            _ => {}
        }
        if let (Some(h), Some(screen), true) = (&self.hyprland, screen, self.ask_at.is_some_and(|t| now >= t)) {
            self.ask_at = None;
            self.window = h.has_window(screen);
        }
        let look = now + LOOK;
        let next = self.ask_at.filter(|_| self.hyprland.is_some()).map_or(look, |t| t.max(now + Duration::from_millis(1)).min(look));
        (self.window || over || self.battery, Some(next))
    }
}

/// Whether a battery of the computer itself is being used, by the kernel's files in `dir`. A mouse's
/// or a headset's battery has the scope `Device`.
fn on_battery(dir: &Path) -> bool {
    let read = |p: &Path, f: &str| std::fs::read_to_string(p.join(f)).map(|s| s.trim().to_string()).unwrap_or_default();
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
        let p = e.path();
        read(&p, "type") == "Battery" && read(&p, "scope") != "Device" && read(&p, "status") == "Discharging"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_computers_own_battery_counts() {
        let dir = gay_test_tmp::dir().join(format!("power-{}", std::process::id()));
        let put = |name: &str, files: &[(&str, &str)]| {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            for (f, text) in files {
                std::fs::write(dir.join(name).join(f), format!("{text}\n")).unwrap();
            }
        };
        assert!(!on_battery(&dir), "a computer without any");
        put("AC", &[("type", "Mains"), ("online", "1")]);
        put("mouse", &[("type", "Battery"), ("scope", "Device"), ("status", "Discharging")]);
        put("BAT0", &[("type", "Battery"), ("status", "Not charging")]);
        assert!(!on_battery(&dir));
        put("BAT0", &[("status", "Discharging")]);
        assert!(on_battery(&dir));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
