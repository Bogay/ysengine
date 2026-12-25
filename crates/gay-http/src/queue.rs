//! [`Http`]: one game's requests, checked, out and answered.

use super::*;

/// The requests of one game: checked, out, and answered.
pub struct Http {
    /// Where a refused or failed request is said (stderr; the game core
    /// sets its own: crates/gay-formats/src/notes.rs).
    pub note: fn(String),
    /// Send requests (an interactive run). Otherwise checked requests are
    /// dropped, and recorded inputs bring their answers.
    pub live: bool,
    /// Checked requests not sent yet.
    pub(crate) queued: Vec<Request>,
    /// Answers that need no network (a bad request), for the next input.
    pub(crate) now: Map<String, Value>,
    /// Answers that came back, for the next input.
    pub(crate) ready: Map<String, Value>,
    /// Online requests: sent, never answered (see `send_unanswered`).
    pub(crate) unanswered: Vec<Request>,
    /// How many of those are still out.
    pub(crate) unanswered_out: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pub(crate) out: usize,
    /// A restart (init again) forgets requests from before it.
    pub(crate) generation: u64,
    pub(crate) tx: Sender<(u64, String, Answer)>,
    pub(crate) rx: Receiver<(u64, String, Answer)>,
    /// Pictures that came back for `"as" "image"` requests, for the
    /// renderer (crates/gay/src/app/effects.rs), by name.
    pub images: Vec<(String, crate::load_media::NetImage)>,
    /// Asset packs that came back for `"as" "pack"` requests and passed
    /// [`HttpHooks::pack_check`], to mount (crates/gay-packages/src/runtime_packs.rs).
    pub packs: Vec<CheckedPack>,
    /// How requests go out (None: they fail).
    pub transport: Option<Box<dyn Transport>>,
    /// The game's stored secrets, by name, for headers that name one.
    pub secrets: Box<dyn SecretStore>,
    /// Requests waiting for the secrets store to open (queued, unanswered).
    pub(crate) held: (Vec<Request>, Vec<Request>),
    /// Game packages coming: request id, progress, and the progress the
    /// game last saw (`input.http-progress`).
    pub(crate) downloads: Vec<(String, Progress, (u64, u64))>,
    /// Requests go only to public addresses: none to this machine or its
    /// network, by name ([`local_name`]) or as resolved ([`local_ip`]). A
    /// sandboxed game's (crates/gay-core/src/sandbox.rs).
    pub public_only: bool,
    /// The folder the game's page is in, in the browser: a request whose
    /// `url` is a path reads a file there ([`beside_page`]).
    pub page: Option<String>,
    /// The program's pack check (the transport has its own copy of the rest).
    pub hooks: HttpHooks,
}

impl Default for Http {
    fn default() -> Self {
        let (tx, rx) = channel();
        Http { note: |line| eprintln!("{line}"), live: false, queued: Vec::new(), now: Map::new(), ready: Map::new(), unanswered: Vec::new(), unanswered_out: Default::default(), out: 0, generation: 0, tx, rx, images: Vec::new(), packs: Vec::new(), transport: default_transport(), secrets: Box::new(std::collections::BTreeMap::new()), held: Default::default(), downloads: Vec::new(), public_only: false, page: None, hooks: HttpHooks::default() }
    }
}

impl Http {
    /// Forget every request: a restart.
    pub fn reset(&mut self) {
        self.generation += 1;
        self.queued.clear();
        self.unanswered.clear();
        self.held.0.clear();
        self.held.1.clear();
        self.now.clear();
        self.ready.clear();
        self.images.clear();
        self.packs.clear();
        self.downloads.clear();
    }

    /// Before an update: when not live, forget what no input will answer (a
    /// hosted game, whose inputs never carry http), so nothing piles up. A
    /// live game's queue waits for the next pump.
    pub fn settle(&mut self) {
        if !self.live {
            self.queued.clear();
            self.now.clear();
        }
    }

    /// Take the `http` effects out of fx: check each, and queue it or note
    /// its answer. Returns the other effects. Offline only: online games send
    /// from a settled tick instead (`Game::take_http`, `send_unanswered`).
    pub fn take(&mut self, fx: Vec<Value>, allow: &[String]) -> Vec<Value> {
        let (reqs, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(is_effect);
        if reqs.is_empty() {
            return rest;
        }
        for e in &reqs {
            match check_beside(e, allow, self.page.as_deref().filter(|_| !self.public_only)).and_then(|r| self.public(r)) {
                Ok(r) => self.queued.push(r),
                Err(a) => {
                    (self.note)(format!("[http] {}: {}", request_id(e), a["error"].as_str().unwrap_or("")));
                    self.now.insert(request_id(e), a);
                }
            }
        }
        rest
    }

    /// Online: check an `http` effect of a settled tick and send it, with
    /// nobody told the answer (a refused request is only logged). The caller
    /// has chosen the one machine that sends.
    pub fn send_unanswered(&mut self, e: &Value, allow: &[String]) {
        match check_beside(e, allow, self.page.as_deref().filter(|_| !self.public_only)).and_then(|r| self.public(r)) {
            Ok(r) => self.unanswered.push(r),
            Err(a) => (self.note)(format!("[http] {}: {}", request_id(e), a["error"].as_str().unwrap_or(""))),
        }
        self.pump();
    }

    /// With [`Http::public_only`]: refuse a request to this machine or its
    /// network by name, and mark it to refuse one that resolves there.
    fn public(&self, mut r: Request) -> Result<Request, Value> {
        if !self.public_only {
            return Ok(r);
        }
        refuse_local(&r.url)?;
        r.public_only = true;
        Ok(r)
    }

    /// Send the queued requests (when live), and collect the answers that
    /// came back.
    pub fn pump(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        let mut unanswered = std::mem::take(&mut self.held.1);
        unanswered.append(&mut self.unanswered);
        for mut r in unanswered {
            let Some(transport) = self.transport.as_ref().filter(|_| self.live) else { continue };
            match fill_from(&mut r, self.secrets.as_mut()) {
                Ok(true) => {}
                Ok(false) => {
                    self.held.1.push(r);
                    continue;
                }
                Err(a) => {
                    (self.note)(format!("[http] {}: {}", r.id, a["error"].as_str().unwrap_or("")));
                    continue;
                }
            }
            if self.unanswered_out.load(Relaxed) >= MAX_IN_FLIGHT {
                (self.note)(format!("[http] {}: more than {MAX_IN_FLIGHT} requests out at once", r.id));
                continue;
            }
            self.unanswered_out.fetch_add(1, Relaxed);
            let out = self.unanswered_out.clone();
            transport.send(r, Box::new(move |_| {
                out.fetch_sub(1, Relaxed);
            }));
        }
        let mut queued = std::mem::take(&mut self.held.0);
        queued.append(&mut self.queued);
        for mut r in queued {
            if !self.live {
                // A replay, shot or test: the recording answers it, if anything.
                continue;
            }
            match fill_from(&mut r, self.secrets.as_mut()) {
                Ok(true) => {}
                Ok(false) => {
                    self.held.0.push(r);
                    continue;
                }
                Err(a) => {
                    (self.note)(format!("[http] {}: {}", r.id, a["error"].as_str().unwrap_or("")));
                    self.now.insert(r.id.clone(), a);
                    continue;
                }
            }
            if self.out >= MAX_IN_FLIGHT {
                self.now.insert(r.id.clone(), failed(format!("more than {MAX_IN_FLIGHT} requests out at once")));
                continue;
            }
            let Some(transport) = &self.transport else {
                self.now.insert(r.id.clone(), failed("no network here"));
                continue;
            };
            // Only a platform that checks release statements fetches them:
            // an unchecked one would look like a checked one to the game.
            if r.release.is_some() && self.hooks.release.is_none() {
                self.now.insert(r.id.clone(), failed("release statements are checked on the desktop only, for now"));
                continue;
            }
            self.out += 1;
            if let Some(ask) = r.pack.as_ref().filter(|a| a.game) {
                self.downloads.push((r.id.clone(), ask.progress.clone(), (u64::MAX, 0)));
            }
            let (tx, generation, id) = (self.tx.clone(), self.generation, r.id.clone());
            transport.send(r, Box::new(move |a| {
                let _ = tx.send((generation, id, a));
            }));
        }
        while let Ok((generation, id, a)) = self.rx.try_recv() {
            self.out = self.out.saturating_sub(1);
            if generation == self.generation {
                self.downloads.retain(|(d, _, _)| *d != id);
                self.images.extend(a.image);
                let value = match a.pack {
                    Some(p) => {
                        let status = p.status;
                        match self.hooks.pack_check.map(|check| check(p)) {
                            Some(Ok((pack, value))) => {
                                self.packs.push(pack);
                                value
                            }
                            Some(Err(e)) => json!({"ok": false, "status": status, "error": format!("http: the pack: {e}")}),
                            None => failed("asset packs can't be loaded here"),
                        }
                    }
                    None => a.value,
                };
                self.ready.insert(id, value);
            }
        }
    }

    /// Is there an answer for the next input (or a request to send)? Pumps.
    pub fn waiting(&mut self) -> bool {
        self.pump();
        !self.now.is_empty() || !self.ready.is_empty() || self.downloads.iter().any(|(_, p, seen)| p.get() != *seen)
    }

    /// Requests sent and not answered yet.
    #[cfg(test)]
    pub fn out(&self) -> usize {
        self.out
    }

    /// Put the answers into input.http. An input that already has http (a
    /// replay) keeps its recorded answers.
    pub fn answer(&mut self, input: &mut Value) {
        self.pump();
        if !input.is_object() {
            return;
        }
        if !self.downloads.is_empty() && input.get("http-progress").is_none() {
            let mut all = Map::new();
            for (id, p, seen) in &mut self.downloads {
                *seen = p.get();
                all.insert(id.clone(), json!({"got": seen.0, "size": if seen.1 > 0 { json!(seen.1) } else { Value::Null }}));
            }
            input["http-progress"] = Value::Object(all);
        }
        if self.now.is_empty() && self.ready.is_empty() {
            return;
        }
        let mut all = std::mem::take(&mut self.now);
        all.extend(std::mem::take(&mut self.ready));
        if input.get("http").is_none() {
            input["http"] = Value::Object(all);
        }
    }
}
