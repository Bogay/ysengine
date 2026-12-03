//! Crash handling for the windowed commands (`run`, `edit`, `replay` and a
//! bundled game started with no arguments).
//!
//! - A panic hook writes a crash log, `crash.log`, and says where it is: for
//!   a bundled game, in its folder in the player's data folder, next to
//!   `saves/` (the bundle's own folder may be read-only); else in the game's
//!   folder (for `edit`, the folder being edited). When that folder can't be
//!   written, the log goes to the temp folder.
//! - An error that stops the engine (no GPU, no display, a game that doesn't
//!   load) is logged the same way, with a readable message (see `main`).
//! - The window survives a panic in the engine and shows a crash screen with
//!   the log's path (`App::crash` in main.rs), and a bundled game shows a
//!   player-facing screen for a YS error instead of the developer overlay.
//!
//! `GAY_ENGINE_CRASH_TEST=N` makes the engine panic at tick N of a windowed
//! run, to try the crash screen and log.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What the crash log says about the run.
struct Ctx {
    /// Where crash.log goes.
    dir: PathBuf,
    /// The game's title, once its config is read.
    title: String,
    game: PathBuf,
}

static CTX: Mutex<Option<Ctx>> = Mutex::new(None);
/// The last crash this run logged: (one-line message, log path).
static LAST: Mutex<Option<(String, PathBuf)>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Start crash handling for a windowed run of the game in `game`; crash.log
/// goes in `log_dir`. Installs the panic hook (once).
pub fn install(game: &Path, log_dir: &Path) {
    let first = lock(&CTX).is_none();
    *lock(&CTX) = Some(Ctx {
        dir: log_dir.to_path_buf(),
        title: String::new(),
        game: game.to_path_buf(),
    });
    if !first {
        return;
    }
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if crate::load::is_catching() {
            return; // a decoder's panic, turned into a load error
        }
        default(info);
        let msg = payload_text(info.payload());
        let place = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_string();
        let bt = std::backtrace::Backtrace::force_capture();
        let body = format!("panic in thread {thread} at {place}:\n{msg}\n\nbacktrace:\n{bt}");
        if let Some(p) = write("the engine crashed (a panic)", &body) {
            eprintln!("crash log: {}", p.display());
            *lock(&LAST) = Some((msg, p));
        }
    }));
}

/// The game's title, for the log.
pub fn set_title(title: &str) {
    if let Some(c) = lock(&CTX).as_mut() {
        c.title = title.to_string();
    }
}

/// The last crash logged this run: (message, log path).
pub fn last() -> Option<(String, PathBuf)> {
    lock(&LAST).clone()
}

/// Write crash.log (replacing an older one) with what happened; returns its
/// path, or None when crash handling is off or nothing could be written.
pub fn write(what: &str, details: &str) -> Option<PathBuf> {
    let (dir, title, game) = {
        let ctx = lock(&CTX);
        let c = ctx.as_ref()?;
        (c.dir.clone(), c.title.clone(), c.game.clone())
    };
    let text = log_text(what, details, &title, &game);
    for dir in [dir, std::env::temp_dir()] {
        let name = if dir == std::env::temp_dir() {
            "gay-engine-crash.log"
        } else {
            "crash.log"
        };
        let p = dir.join(name);
        // A bundle's data folder may not exist before its first save.
        let _ = std::fs::create_dir_all(&dir);
        if std::fs::write(&p, &text).is_ok() {
            return Some(std::fs::canonicalize(&p).unwrap_or(p));
        }
    }
    None
}

/// Log an error that ended the run, unless this run already logged a crash
/// (a panic's log says more than the error it turns into).
pub fn log_error(e: &anyhow::Error) -> Option<PathBuf> {
    if last().is_some() {
        return None;
    }
    let p = write("the engine stopped with an error", &format!("{e:?}"))?;
    *lock(&LAST) = Some((format!("{e:#}"), p.clone()));
    Some(p)
}

fn log_text(what: &str, details: &str, title: &str, game: &Path) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let when = time::OffsetDateTime::from_unix_timestamp(secs as i64)
        .map(|t| t.to_string())
        .unwrap_or_default();
    let args: Vec<String> = std::env::args().collect();
    format!(
        "GAY Engine crash log\n\n{what}\n\n\
         time:    {when}\n\
         engine:  gay-engine {} ({} {})\n\
         game:    {} ({})\n\
         command: {}\n\n\
         {details}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        if title.is_empty() { "?" } else { title },
        game.display(),
        args.join(" "),
    )
}

/// The text a panic was raised with.
pub fn payload_text(p: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "(no message)".into()
    }
}

/// The tick `GAY_ENGINE_CRASH_TEST` asks for a panic at.
pub fn test_panic_tick() -> Option<u64> {
    std::env::var("GAY_ENGINE_CRASH_TEST")
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// The crash screen's text (the window survives a panic; see main.rs).
pub fn screen_text(msg: &str, log: Option<&Path>) -> String {
    let mut t = format!(
        "[crash] Something went wrong inside the engine, so the game stopped.\n\n{}\n\n",
        first_lines(msg, 6)
    );
    match log {
        Some(p) => t += &format!("The details are in {}\n\n", p.display()),
        None => t += "No crash log could be written.\n\n",
    }
    t + "Press Esc or close the window to quit."
}

/// A bundled game's screen for a YS error: for players, not the developer
/// overlay ("fix the code and save").
pub fn player_error_text(err: &str, log: Option<&Path>) -> String {
    // libys's stack of calls is for the log, not the screen.
    let err = err.split("GLJ Stack:").next().unwrap_or(err);
    let mut t = format!(
        "[stopped] The game hit an error and can't go on.\n\n{}\n\n",
        first_lines(err, 6)
    );
    if let Some(p) = log {
        t += &format!(
            "The details are in {}\nSending that file to the game's maker helps them fix it.\n\n",
            p.display()
        );
    }
    t + "Press Esc or close the window to quit."
}

fn first_lines(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.trim().lines().collect();
    let mut out = lines[..lines.len().min(n)].join("\n");
    if lines.len() > n {
        out += "\n...";
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_and_screens() {
        let t = log_text(
            "the engine crashed (a panic)",
            "panic in thread main at x.rs:1:\nboom",
            "Pong",
            Path::new("games/pong"),
        );
        assert!(
            t.starts_with("GAY Engine crash log\n\nthe engine crashed (a panic)\n"),
            "{t}"
        );
        assert!(t.contains("game:    Pong (games/pong)"), "{t}");
        assert!(
            t.contains(&format!("gay-engine {}", env!("CARGO_PKG_VERSION"))),
            "{t}"
        );
        assert!(t.ends_with("boom\n"), "{t}");

        let long = (1..=9)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let s = screen_text(&long, Some(Path::new("/tmp/crash.log")));
        assert!(s.starts_with("[crash] "), "{s}");
        assert!(s.contains("line 6\n...\n") && !s.contains("line 7"), "{s}");
        assert!(s.contains("/tmp/crash.log"), "{s}");
        let p = player_error_text("update(): boom\n\n\nGLJ Stack:\n(die \"boom\")", None);
        assert!(!p.contains("GLJ") && p.contains("boom\n\nPress Esc"), "{p}");
        assert!(
            p.starts_with("[stopped] ") && p.contains("update(): boom") && p.ends_with("to quit."),
            "{p}"
        );
        assert_eq!(payload_text(&"x"), "x");
        assert_eq!(payload_text(&String::from("y")), "y");
    }
}
