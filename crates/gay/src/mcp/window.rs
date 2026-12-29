//! `gay mcp --edit --window`: the editor window a person has open on this folder, once they let an
//! agent in (src/app/agent.rs says what goes over the link).

use crate::remote::{Join, join, open_on};
use base64::Engine;
use gay_mcp::{Host, Link, Place};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

/// As long as a command without a window may take (a Blender import).
const PATIENCE: Duration = Duration::from_secs(360);

pub(super) struct Windows {
    pub(super) dir: PathBuf,
}

impl Host for Windows {
    fn open(&mut self, _: u64, _: bool) -> Result<Box<dyn Link>, String> {
        let mut why = None;
        for w in open_on(&self.dir) {
            match join(w.port, &w.token) {
                Join::Linked(to, from) => return Ok(Box::new(Window { to, from, calls: 0 })),
                Join::Gone => w.forget(),
                Join::Refused(e) => why = Some(e),
            }
        }
        let dir = self.dir.display();
        Err(why.unwrap_or_else(|| format!("No editor window lets an agent in for this game. Ask the person to open one with `gay edit {dir}` and to turn on \"Agent may only look\" or \"Agent may edit\" in its Aa menu (at the right end of the toolbar), then call again.")))
    }

    fn dir(&self) -> &Path {
        &self.dir
    }

    fn place(&self) -> Place {
        Place::Window
    }
}

struct Window {
    to: Sender<String>,
    from: Receiver<Option<String>>,
    /// The tool calls so far: what one changes is one undo step.
    calls: u64,
}

impl Link for Window {
    fn begin(&mut self) {
        self.calls += 1;
    }

    fn ask(&mut self, cmd: &Value) -> Result<Value, String> {
        // The window writes no files for an agent: its picture comes here.
        let out = (cmd["cmd"] == "shot").then(|| cmd["out"].as_str().unwrap_or("").to_string());
        let req = if out.is_some() { json!({"shot": true}) } else { json!({"cmd": cmd, "call": self.calls}) };
        let ended = || "The editor's window has closed, or its person turned the agent off.".to_string();
        self.to.send(req.to_string()).map_err(|_| ended())?;
        let r = match self.from.recv_timeout(PATIENCE) {
            Ok(Some(text)) => gay_formats::load::load::<gay_formats::load::RemoteMessage>(&text).map(|m| Value::Object(m.0)).map_err(|e| format!("the editor's reply: {e}"))?,
            Ok(None) | Err(RecvTimeoutError::Disconnected) => return Err(ended()),
            Err(RecvTimeoutError::Timeout) => return Err(format!("the editor's window did not answer for {} seconds", PATIENCE.as_secs())),
        };
        if let Some(p) = r["problem"].as_str() {
            return Ok(json!({"ok": false, "cmd": cmd["cmd"], "error": p}));
        }
        let Some(out) = out else { return Ok(r) };
        let png = r["shot"]["png"].as_str().ok_or("no picture came")?;
        let png = base64::engine::general_purpose::STANDARD.decode(png).map_err(|e| format!("the picture: {e}"))?;
        Ok(match std::fs::write(&out, png) {
            Ok(()) => json!({"ok": true, "cmd": "shot", "path": out}),
            Err(e) => json!({"ok": false, "cmd": "shot", "error": format!("writing {out}: {e}")}),
        })
    }
}
