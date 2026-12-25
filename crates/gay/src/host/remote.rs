//! A game on another device in the hosts (src/remote/): `{"game" "listen"
//! "id" id}` makes a host that waits for a game to link (`gay run <game>
//! --remote URL`), then talks with it as with a hosted game's process. It
//! updates itself, so the host only polls it and passes on pause, play,
//! step and scene edits; the other effects go as they would to a hosted game.

use super::{Host, Hosts, Proc};
use gay_render::draw::HostedView;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often a linked game is asked how it is.
const POLL_EVERY: Duration = Duration::from_millis(100);

impl Hosts {
    /// `{"game" "listen" "id" id "port" p "dir" d "web" true}`: wait for a
    /// remote game on port `p` (src/remote/mod.rs's DEFAULT_PORT; 0 for any).
    /// `dir` is its folder here, when it has one; with `web`, a browser on
    /// the network can play it from there, linked (src/remote/web.rs).
    pub(super) fn listen(&mut self, id: &str, e: &Value) {
        self.dirty = true;
        self.games.remove(id);
        let dir = e.get("dir").and_then(Value::as_str).map(|d| self.resolve("dir", d, true));
        let mut h = Host::new(self.root.join("-"), false, e.clone());
        match &dir {
            Some(Ok(d)) => h.dir = d.clone(),
            Some(Err(problem)) => h.error = Some(problem.clone()),
            None => {}
        }
        let port = match e.get("port") {
            None | Some(Value::Null) => Ok(crate::remote::DEFAULT_PORT),
            Some(p) => p.as_u64().and_then(|p| u16::try_from(p).ok()).ok_or_else(|| format!("game listen: port is a number up to 65535, not {p}")),
        };
        let web = e.get("web") == Some(&Value::Bool(true));
        let folder = match (&dir, web) {
            (Some(Ok(d)), _) => Ok(Some(d.clone())),
            (_, true) => Err("game listen: web wants the game's dir".to_string()),
            _ => Ok(None),
        };
        if h.error.is_none() {
            match port.and_then(|p| folder.and_then(|d| crate::remote::Listener::start(p, d, web).map_err(|e| format!("{e:#}")))) {
                Ok(l) => h.remote = Some(l),
                Err(problem) => h.error = Some(problem),
            }
        }
        self.games.insert(id.to_string(), h);
    }
}

impl Host {
    /// A game effect for a remote game. The ones that move a game go to it
    /// as requests; the rest as for a hosted game.
    pub(super) fn remote_effect(&mut self, what: &str, e: &Value) -> bool {
        match what {
            "play" | "pause" => self.send(json!({"op": what})),
            "step" => {
                let n = e.get("ticks").and_then(Value::as_u64).unwrap_or(1);
                // `input` and `inputs` go with it: the game runs those updates on
                // them in place of its device's own (src/remote/serve.rs).
                let mut req = json!({"op": "step", "ticks": n});
                for k in ["input", "inputs"] {
                    if let Some(v) = e.get(k).filter(|v| !v.is_null()) {
                        req[k] = v.clone();
                    }
                }
                self.send(req);
            }
            "scene-edit" => self.send(json!({"op": "scene-edit", "edit": e.get("edit").cloned().unwrap_or(Value::Null)})),
            "shot" => self.send(match e.get("width") {
                Some(w) if w.is_u64() => json!({"op": "shot", "width": w}),
                _ => json!({"op": "shot"}),
            }),
            "state" | "set-state" | "debug" | "profile" | "eval" | "close" => return false,
            other => gay_formats::note!("[host] a remote game can't {other} (it runs on its own device)"),
        }
        true
    }

    /// Take a link the listener got, and ask a linked game how it is (each
    /// time the hosts look, so a turn-based host sees it too: an answer wakes
    /// it). Whether anything changed.
    pub(super) fn remote_advance(&mut self) -> bool {
        let Some(l) = &mut self.remote else { return false };
        if self.proc.is_none() {
            let Some((tx, rx)) = l.take() else { return false };
            self.proc = Some(Proc { child: None, tx: Some(tx), rx });
            self.error = None;
            self.news = true;
            self.side.polled = None;
        }
        if self.busy() {
            return false;
        }
        // The game's files changed here: it reloads them (src/remote/sync.rs).
        if let Some(files) = self.remote.as_mut().and_then(crate::remote::Listener::changed_files) {
            self.send(json!({"op": "files", "files": files}));
            return true;
        }
        if self.side.polled.is_some_and(|t| t.elapsed() < POLL_EVERY) {
            return false;
        }
        self.side.polled = Some(Instant::now());
        self.send(json!({"op": "poll"}));
        true
    }

    /// Its link ended: it waits for the game to link again.
    pub(super) fn unlinked(&mut self) {
        self.proc = None;
        self.playing = false;
        self.sent.clear();
        self.debug = None;
        self.error = None;
        self.news = true;
        self.note(None);
    }

    /// What `input.games` says about a remote game: `remote` (see
    /// `Listener::status`), and "waiting" until a game links.
    pub(super) fn remote_status(&self, s: &mut Value) {
        let Some(l) = &self.remote else { return };
        s["remote"] = l.status();
        if self.proc.is_none() && self.error.is_none() {
            s["status"] = json!("waiting");
        }
    }
}

/// A linked game's side of its host: when it was last asked how it is, and its last picture.
#[derive(Default)]
pub(super) struct Side {
    polled: Option<Instant>,
    pub(super) shot: Shot,
}

/// The folder name a remote game's mount is known by (its pictures go with its assets).
pub(super) const SHOTS: &str = ".remote-shots";

/// A remote game's last picture: its number and PNG bytes, which its viewport
/// draws as the sprite `remote-shot-<n>` (a new name each time, so the
/// renderer loads the new one).
#[derive(Clone, Default)]
pub(super) struct Shot(Arc<Mutex<(u64, Vec<u8>)>>);

impl Shot {
    /// Its game's assets in `dir`, with the pictures among them.
    pub(super) fn assets(&self, dir: &std::path::Path) -> ShotAssets {
        ShotAssets { shot: self.clone(), game: gay_core::packs::GameAssets::of(dir) }
    }
}

pub(super) struct ShotAssets {
    shot: Shot,
    game: gay_core::packs::GameAssets,
}

impl gay_render::gpu::Assets for ShotAssets {
    fn read(&mut self, file: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(n) = file.strip_prefix("remote-shot-").and_then(|f| f.strip_suffix(".png")) else { return self.game.read(file) };
        let s = self.shot.0.lock().unwrap_or_else(|e| e.into_inner());
        if n == s.0.to_string() { Ok(Some(s.1.clone())) } else { Err(format!("no picture {file}")) }
    }
}

impl Host {
    /// What its assets are mounted as: a remote game's pictures come with them.
    pub(super) fn mount_key(&self) -> std::path::PathBuf {
        if self.remote.is_some() { self.dir.join(SHOTS) } else { self.dir.clone() }
    }

    pub(super) fn mount(&self, gpu: &mut gay_render::gpu::Gpu, id: &str) {
        match self.remote {
            Some(_) => gpu.mount(id, self.side.shot.assets(&self.dir)),
            None => gpu.mount(id, gay_core::packs::GameAssets::of(&self.dir)),
        }
    }

    /// A reply's picture (`shot`), drawn in its viewport from then on.
    pub(super) fn take_shot(&mut self, r: &Value) {
        use base64::Engine as _;
        let Some(shot) = r.get("shot") else { return self.note(self.error.clone()) };
        let Some(png) = shot.get("png").and_then(Value::as_str).and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok()) else {
            return gay_formats::note!("[host] a remote game's picture that is not base64");
        };
        let n = {
            let mut s = self.side.shot.0.lock().unwrap_or_else(|e| e.into_inner());
            *s = (s.0 + 1, png);
            s.0
        };
        // The renderer keeps each picture's texture until its assets reload.
        if n % 16 == 0 {
            self.reloaded = true;
        }
        let size = |i: usize, d: u64| shot.get("size").and_then(|s| s.get(i)).and_then(Value::as_u64).unwrap_or(d) as u32;
        let (w, h) = (size(0, 800), size(1, 600));
        self.view = Arc::new(HostedView {
            view: Arc::new(vec![json!({"sprite": format!("remote-shot-{n}"), "x": 0, "y": 0, "w": w, "h": h})]),
            before: None,
            size: (w, h),
            scale: self.config.get("scale").and_then(Value::as_str).unwrap_or("fit").to_string(),
            background: json!([0, 0, 0, 1]),
            error: self.error.clone(),
            linear: true,
        });
    }
}
