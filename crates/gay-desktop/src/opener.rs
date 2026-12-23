//! The `open` effect: open a web address (http, https or mailto) in the
//! player's browser or mail app, through the system's opener (`xdg-open`,
//! macOS `open`, Windows' URL handler). Only a live window opens anything:
//! tests, shots, replays and hosted games don't, and online games drop it
//! (each machine runs every player's update, so one player's click would open
//! the page on everyone's machine).

/// The longest address `open` takes, in bytes.
pub const MAX_URL: usize = 2048;

/// The address of an `open` effect, checked: an http, https or mailto
/// address, no spaces or control characters, at most `MAX_URL` bytes.
pub fn url(v: &serde_json::Value) -> Result<&str, String> {
    let Some(s) = v.as_str() else { return Err(format!("open wants an address (http, https or mailto), not {v}")) };
    if s.len() > MAX_URL {
        return Err(format!("open: the address is longer than {MAX_URL} bytes"));
    }
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("open: the address has a space or a control character: {s:?}"));
    }
    let lower = s.to_ascii_lowercase();
    let ok = ["http://", "https://"].iter().any(|p| lower.starts_with(p) && lower.len() > p.len())
        || (lower.starts_with("mailto:") && lower.len() > "mailto:".len());
    if !ok {
        return Err(format!("open takes http, https and mailto addresses only, not {s:?}"));
    }
    Ok(s)
}

/// Open a checked address with the system's opener, without waiting for it.
/// Prints `[open] address` either way, and why when it could not.
pub fn open(url: &str) {
    println!("[open] {url}");
    if let Err(e) = spawn(url) {
        // The address may hold a token: it is on stdout, not in the log.
        gay_formats::note!("[open] no system opener ({e})");
    }
}

/// Hand `url` to the system's opener, without waiting for it. Callers check
/// the address first.
pub fn spawn(url: &str) -> std::io::Result<()> {
    let mut cmd = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        // Not `cmd /c start`, which would read & and ^ in the address.
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    cmd.arg(url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let mut child = cmd.spawn()?;
    // Wait on another thread, so the opener leaves no zombie behind.
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn open_takes_web_and_mail_addresses_only() {
        for ok in ["https://example.com/a?b=1&c=2", "http://x", "HTTPS://Example.com", "mailto:me@example.com"] {
            assert_eq!(url(&json!(ok)), Ok(ok), "{ok}");
        }
        let err = |v| url(&v).unwrap_err();
        assert!(err(json!("file:///etc/passwd")).contains("http, https and mailto"));
        assert!(err(json!("javascript:alert(1)")).contains("http, https and mailto"));
        assert!(err(json!("https://")).contains("http, https and mailto"));
        assert!(err(json!("/home/me/notes.md")).contains("http, https and mailto"));
        assert!(err(json!("https://x.com/a b")).contains("space"));
        assert!(err(json!("https://x.com/\n")).contains("control"));
        assert!(err(json!(3)).contains("wants an address"));
        assert!(err(json!(format!("https://{}", "a".repeat(MAX_URL)))).contains("longer than"));
    }
}
