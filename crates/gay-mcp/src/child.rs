//! The process of the game, or of the editor: JSON lines on its stdin and stdout, one reply a request.

use crate::{Host, Link};
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The lines of the process's stderr kept to say why it ended.
const LAST_WORDS: usize = 20;

/// Starts games as `program args.. --seed N`, with `--live` when their requests go out.
pub struct Processes {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub live: bool,
    pub dir: PathBuf,
    /// What runs in it, for messages: `game`.
    pub what: &'static str,
    /// The longest wait for a reply. A runaway loop of YS stops itself after 5 seconds; this is
    /// for an engine that hangs.
    pub patience: Duration,
}

impl Host for Processes {
    fn open(&mut self, seed: u64, again: bool) -> Result<Box<dyn Link>, String> {
        let mut child = Command::new(&self.program)
            .args(&self.args)
            .args(["--seed", &seed.to_string()])
            .args((self.live && !again).then_some("--live"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("starting the {}: {e}", self.what))?;
        let (Some(to), Some(from), Some(err)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            return Err(format!("starting the {}: no pipes to it", self.what));
        };
        let (tx, replies) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(from).lines().map_while(Result::ok) {
                // Where the reply channel is the plain stdout (Windows), the game's own prints
                // are between the replies.
                let Ok(reply) = gay_formats::load::trusted_json(&line) else { continue };
                if tx.send(reply).is_err() {
                    break;
                }
            }
        });
        Ok(Box::new(Process { child, to: Some(to), replies, said: LastWords::of(err), what: self.what, patience: self.patience }))
    }

    fn dir(&self) -> &Path {
        &self.dir
    }
}

/// The last lines a process wrote on its stderr, to say why it ended.
pub struct LastWords {
    said: Arc<Mutex<VecDeque<String>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl LastWords {
    pub fn of(stderr: ChildStderr) -> LastWords {
        let said = Arc::new(Mutex::new(VecDeque::new()));
        let keep = said.clone();
        let thread = std::thread::spawn(move || {
            for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                let mut k = keep.lock().unwrap_or_else(|e| e.into_inner());
                if k.len() >= LAST_WORDS {
                    k.pop_front();
                }
                k.push_back(String::from_utf8_lossy(&line).trim_end().to_string());
            }
        });
        LastWords { said, thread: Some(thread) }
    }

    /// All of them, once the process has ended.
    pub fn take(&mut self) -> String {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let said = self.said.lock().unwrap_or_else(|e| e.into_inner());
        said.iter().map(String::as_str).collect::<Vec<_>>().join("\n")
    }
}

struct Process {
    child: Child,
    to: Option<ChildStdin>,
    replies: Receiver<Value>,
    said: LastWords,
    what: &'static str,
    patience: Duration,
}

impl Process {
    /// The process ended: how, and what it said last.
    fn ended(&mut self) -> String {
        let how = self.child.wait().map(|s| s.to_string()).unwrap_or_else(|e| e.to_string());
        format!("the {}'s process ended ({how}): {}", self.what, self.said.take())
    }
}

impl Link for Process {
    fn ask(&mut self, req: &Value) -> Result<Value, String> {
        let sent = self.to.as_mut().is_some_and(|to| writeln!(to, "{req}").and_then(|()| to.flush()).is_ok());
        if !sent {
            return Err(self.ended());
        }
        match self.replies.recv_timeout(self.patience) {
            Ok(v) => Ok(v),
            Err(RecvTimeoutError::Disconnected) => Err(self.ended()),
            Err(RecvTimeoutError::Timeout) => {
                let _ = self.child.kill();
                Err(format!("the {} did not answer for {} seconds and was stopped", self.what, self.patience.as_secs()))
            }
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // Its closed stdin ends it; a game stuck in an update is stopped.
        self.to = None;
        for _ in 0..20 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
