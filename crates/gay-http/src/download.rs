//! One response body as it arrives, without any IO: a driver (ureq's
//! reader in [`crate::send`], `fetch` in the browser) reads the bytes and
//! hands them over; [`Download`] decides which limit applies, counts and
//! stops past it, keeps progress and gives the answer, so a limit or an
//! error message cannot differ between the desktop and the browser.
//!
//! ```text
//! let mut d = Download::new(&req, &Limits::DESKTOP);
//! if d.head(status, content_length) == Step::More {
//!     while let Some(bytes) = read() {          // a read error: d.fail(..)
//!         if d.chunk(bytes) == Step::Stop { break }  // cancel the read
//!     }
//! }
//! d.finish()   // the answer, or image or pack bytes to check
//! ```

use crate::{PackAsk, PackBytes, Request, answer, failed};
use serde_json::Value;
use std::io::Write;
use std::time::Duration;

/// The largest body each kind of response may have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Text (JSON) answers, and the body of any non-2xx response.
    pub response: u64,
    /// `"as" "image"`.
    pub image: u64,
    /// `"as" "pack"`: an asset pack, checked in memory.
    pub pack: u64,
    /// `"as" "pack" "game" true`: a whole game package.
    pub game_pack: u64,
}

impl Limits {
    /// The desktop keeps a game package on disk, so it may be large.
    pub const DESKTOP: Limits = Limits { response: crate::MAX_RESPONSE, image: crate::MAX_IMAGE, pack: crate::MAX_PACK, game_pack: crate::MAX_GAME_PACK };
    /// The page keeps a game package in memory and unpacks at most 64 MiB
    /// of it anyway (gay-formats `load_archive::MAX_TOTAL`).
    pub const BROWSER: Limits = Limits { game_pack: 64 << 20, ..Limits::DESKTOP };
}

/// What the driver does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Read on, and hand over the next chunk.
    More,
    /// Cancel the read and call [`Download::finish`].
    Stop,
}

/// Why a response never came whole, as the driver saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The request's `timeout` ran out.
    Timeout,
    /// The connection or the read failed: the transport's own words.
    Transport(String),
}

/// What a request asked the body to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// An answer with the body as JSON (or text).
    Text,
    /// `"as" "image"`, drawn by this name.
    Image(String),
    /// `"as" "pack"`: its name, the hash it must have, and whether it is a
    /// whole game package.
    Pack { name: String, hash: Option<String>, game: bool },
    /// A script's `"as" "file"`: any bytes, spooled to its file.
    File,
}

/// What a download came to.
#[derive(Debug)]
pub enum Done {
    /// The game's answer as it is: a text response, any non-2xx response,
    /// or a failure.
    Answer(Value),
    /// A 2xx image response's bytes, to decode ([`crate::image_response`]
    /// natively, the renderer's `addImage` in the browser).
    Image { status: u16, name: String, bytes: Vec<u8> },
    /// A 2xx pack response's bytes, to check ([`crate::HttpHooks::pack_check`], or a
    /// game package's keeper).
    Pack(PackBytes),
    /// A 2xx body that went to the spool, whole: its size.
    Spooled { status: u16, size: u64 },
}

impl Done {
    /// The answer for a game, decoding an image here.
    pub fn answer(self) -> crate::Answer {
        match self {
            Done::Answer(v) => v.into(),
            Done::Image { status, name, bytes } => crate::image_response(status, &name, &bytes),
            Done::Pack(p) => crate::Answer { value: Value::Null, image: None, pack: Some(p) },
            Done::Spooled { status, size } => failed(format!("the response ({status}, {size} bytes) went to a file, not to an answer")).into(),
        }
    }
}

/// One response body, told what arrived.
pub struct Download {
    kind: Kind,
    limits: Limits,
    timeout: Duration,
    spool: Option<Box<dyn Write + Send>>,
    status: Option<u16>,
    length: Option<u64>,
    got: u64,
    body: Vec<u8>,
    error: Option<String>,
}

impl std::fmt::Debug for Download {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Download").field("kind", &self.kind).field("status", &self.status).field("got", &self.got).field("error", &self.error).finish_non_exhaustive()
    }
}

impl Download {
    /// A download for a checked request's response.
    pub fn new(req: &Request, limits: &Limits) -> Download {
        let kind = match (&req.image, &req.pack) {
            (Some(name), _) => Kind::Image(name.clone()),
            (None, Some(PackAsk { name, hash, game, .. })) => Kind::Pack { name: name.clone(), hash: hash.clone(), game: *game },
            (None, None) => Kind::Text,
        };
        Download::of(kind, req.timeout, limits)
    }

    /// A download for a body of this kind (`timeout` only words the
    /// [`Failure::Timeout`] answer).
    pub fn of(kind: Kind, timeout: Duration, limits: &Limits) -> Download {
        Download { kind, limits: *limits, timeout, spool: None, status: None, length: None, got: 0, body: Vec::new(), error: None }
    }

    /// A 2xx body goes to `to` (the driver's file) instead of memory; a
    /// non-2xx body is still kept for the answer.
    pub fn spool(mut self, to: Box<dyn Write + Send>) -> Download {
        self.spool = Some(to);
        self
    }

    /// The largest body this response may have: its kind's limit, or the
    /// text limit for a non-2xx status (its body only goes in the answer).
    pub fn limit(&self) -> u64 {
        match (self.ok(), &self.kind) {
            (false, _) | (true, Kind::Text) => self.limits.response,
            (true, Kind::Image(_)) => self.limits.image,
            (true, Kind::Pack { game: false, .. }) => self.limits.pack,
            (true, Kind::Pack { game: true, .. } | Kind::File) => self.limits.game_pack,
        }
    }

    fn ok(&self) -> bool {
        self.status.is_some_and(|s| (200..300).contains(&s))
    }

    /// The status and the size the server gave (`content-length`).
    pub fn head(&mut self, status: u16, length: Option<u64>) -> Step {
        if self.status.is_some() || self.error.is_some() {
            return Step::Stop;
        }
        self.status = Some(status);
        self.length = length;
        match length {
            Some(n) if n > self.limit() => self.too_large(),
            _ => Step::More,
        }
    }

    /// The next bytes of the body.
    pub fn chunk(&mut self, bytes: &[u8]) -> Step {
        if self.status.is_none() || self.error.is_some() {
            return Step::Stop;
        }
        let limit = self.limit();
        // One byte past the limit fails the whole download, wherever the
        // chunks split, so the answer is the same however they come.
        let room = limit.saturating_sub(self.got);
        if bytes.len() as u64 > room {
            self.got = limit + 1;
            return self.too_large();
        }
        self.got += bytes.len() as u64;
        let ok = self.ok();
        match self.spool.as_mut().filter(|_| ok) {
            Some(to) => {
                if let Err(e) = to.write_all(bytes) {
                    self.error = Some(format!("keeping the response: {e}"));
                    return Step::Stop;
                }
            }
            None => self.body.extend_from_slice(bytes),
        }
        Step::More
    }

    fn too_large(&mut self) -> Step {
        self.error = Some(format!("reading the response: more than {} bytes", self.limit()));
        self.body = Vec::new();
        Step::Stop
    }

    /// The read failed or timed out; the first failure is the answer.
    pub fn fail(&mut self, why: Failure) {
        if self.error.is_some() {
            return;
        }
        self.error = Some(match why {
            Failure::Timeout => format!("timed out after {} s", self.timeout.as_secs_f64()),
            Failure::Transport(text) => format!("reading the response: {text}"),
        });
    }

    /// Did it fail or go past its limit?
    pub fn failed(&self) -> bool {
        self.error.is_some()
    }

    /// Bytes so far, and the size the server gave (`input.http-progress`).
    pub fn progress(&self) -> (u64, Option<u64>) {
        (self.got.min(self.limit()), self.length)
    }

    /// The answer, or the bytes a caller checks first.
    pub fn finish(mut self) -> Done {
        if let Some(e) = self.error {
            return Done::Answer(failed(e));
        }
        let Some(status) = self.status else { return Done::Answer(failed("no response")) };
        if !(200..300).contains(&status) {
            return Done::Answer(answer(status, &String::from_utf8_lossy(&self.body)));
        }
        if let Some(mut to) = self.spool.take() {
            return match to.flush() {
                Ok(()) => Done::Spooled { status, size: self.got },
                Err(e) => Done::Answer(failed(format!("keeping the response: {e}"))),
            };
        }
        match self.kind {
            Kind::Text | Kind::File => Done::Answer(answer(status, &String::from_utf8_lossy(&self.body))),
            Kind::Image(name) => Done::Image { status, name, bytes: self.body },
            Kind::Pack { name, hash, .. } => Done::Pack(PackBytes { name, hash, status, bytes: self.body }),
        }
    }
}

/// A response body read through its [`Download`]: each chunk is counted
/// and checked, and a read past the limit or a failed one ends the body
/// (the reason is the Download's). The desktop driver ([`crate::send`]).
#[cfg(feature = "ureq")]
pub(crate) struct Metered<R> {
    pub body: R,
    pub dl: Download,
    /// A game package's progress (`input.http-progress`).
    pub progress: Option<crate::Progress>,
}

#[cfg(feature = "ureq")]
impl<R> Metered<R> {
    pub fn show(&self) {
        if let Some(p) = &self.progress {
            let (got, size) = self.dl.progress();
            p.0.0.store(got, std::sync::atomic::Ordering::Relaxed);
            p.0.1.store(size.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
        }
    }
}

#[cfg(feature = "ureq")]
impl<R: std::io::Read> std::io::Read for Metered<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.dl.failed() {
            return Err(std::io::Error::other("the download failed"));
        }
        let n = match self.body.read(buf) {
            Ok(n) => n,
            Err(e) => {
                let timeout = e.get_ref().and_then(|e| e.downcast_ref::<ureq::Error>()).is_some_and(|e| matches!(e, ureq::Error::Timeout(_)));
                self.dl.fail(if timeout { Failure::Timeout } else { Failure::Transport(e.to_string()) });
                return Err(e);
            }
        };
        if n > 0 && self.dl.chunk(&buf[..n]) == Step::Stop {
            return Err(std::io::Error::other("more than the limit"));
        }
        self.show();
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SMALL: Limits = Limits { response: 8, image: 16, pack: 32, game_pack: 64 };
    const T: Duration = Duration::from_secs(10);

    fn text() -> Kind {
        Kind::Text
    }
    fn image() -> Kind {
        Kind::Image("tile".into())
    }
    fn pack(game: bool) -> Kind {
        Kind::Pack { name: "farm".into(), hash: Some("h".into()), game }
    }

    /// Run a body through, split into chunks of `size` bytes.
    fn run(kind: Kind, status: u16, length: Option<u64>, body: &[u8], size: usize) -> Done {
        let mut d = Download::of(kind, T, &SMALL);
        if d.head(status, length) == Step::More {
            for c in body.chunks(size.max(1)) {
                if d.chunk(c) == Step::Stop {
                    break;
                }
            }
        }
        d.finish()
    }

    /// What a Done says, comparable.
    fn said(d: Done) -> Value {
        match d {
            Done::Answer(v) => v,
            Done::Image { status, name, bytes } => json!({"image": name, "status": status, "bytes": bytes}),
            Done::Pack(p) => json!({"pack": p.name, "hash": p.hash, "status": p.status, "bytes": p.bytes}),
            Done::Spooled { status, size } => json!({"spooled": size, "status": status}),
        }
    }

    fn error(v: &Value) -> &str {
        v["error"].as_str().unwrap_or("")
    }

    #[test]
    fn the_case_table() {
        // (kind, status, content-length, body, what the answer has)
        type Case<'a> = (Kind, u16, Option<u64>, &'a [u8], Value);
        let cases: Vec<Case> = vec![
            (text(), 200, None, br#"{"a":1}"#, json!({"ok": true, "status": 200, "body": {"a": 1}})),
            (text(), 200, Some(7), br#"{"a":1}"#, json!({"ok": true, "status": 200, "body": {"a": 1}})),
            (text(), 200, None, b"hi", json!({"ok": true, "status": 200, "text": "hi"})),
            (text(), 404, None, b"gone", json!({"ok": false, "status": 404, "text": "gone"})),
            (text(), 200, None, b"", json!({"ok": true, "status": 200, "body": null})),
            // At the limit is fine; one past fails, from the header or the bytes.
            (text(), 200, None, b"12345678", json!({"ok": true, "status": 200, "body": 12345678})),
            (text(), 200, None, b"123456789", json!({"ok": false, "status": 0, "error": "http: reading the response: more than 8 bytes"})),
            (text(), 200, Some(9), b"", json!({"ok": false, "status": 0, "error": "http: reading the response: more than 8 bytes"})),
            // Not UTF-8: kept as text, as the browser's fetch does.
            (text(), 200, None, b"\xff", json!({"ok": true, "status": 200, "text": "\u{fffd}"})),
            // An image or pack: its own limit when 2xx, the text one when not.
            (image(), 200, None, b"0123456789abcdef", json!({"image": "tile", "status": 200, "bytes": b"0123456789abcdef".to_vec()})),
            (image(), 200, None, b"0123456789abcdefg", json!({"ok": false, "status": 0, "error": "http: reading the response: more than 16 bytes"})),
            (image(), 500, None, b"0123456789", json!({"ok": false, "status": 0, "error": "http: reading the response: more than 8 bytes"})),
            (image(), 500, None, b"oops", json!({"ok": false, "status": 500, "text": "oops"})),
            (pack(false), 200, Some(20), &[7; 20], json!({"pack": "farm", "hash": "h", "status": 200, "bytes": vec![7u8; 20]})),
            (pack(false), 200, Some(33), &[7; 20], json!({"ok": false, "status": 0, "error": "http: reading the response: more than 32 bytes"})),
            (pack(true), 200, None, &[7; 40], json!({"pack": "farm", "hash": "h", "status": 200, "bytes": vec![7u8; 40]})),
            (pack(true), 200, Some(65), &[], json!({"ok": false, "status": 0, "error": "http: reading the response: more than 64 bytes"})),
            (pack(true), 403, None, b"no", json!({"ok": false, "status": 403, "text": "no"})),
        ];
        for (i, (kind, status, length, body, want)) in cases.into_iter().enumerate() {
            let got = said(run(kind, status, length, body, usize::MAX));
            for (k, v) in want.as_object().unwrap() {
                assert_eq!(&got[k], v, "case {i}: {got}");
            }
        }
    }

    #[test]
    fn any_split_gives_the_same_answer() {
        // A small LCG: deterministic, no extra dependency.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            seed >> 33
        };
        for _ in 0..2000 {
            let len = (next() % 80) as usize;
            let body: Vec<u8> = (0..len).map(|_| (next() % 256) as u8).collect();
            let status = [200, 201, 404, 500][(next() % 4) as usize];
            let kind = [text(), image(), pack(false), pack(true)][(next() % 4) as usize].clone();
            let whole = said(run(kind.clone(), status, None, &body, usize::MAX));
            let size = 1 + (next() % 9) as usize;
            assert_eq!(said(run(kind, status, None, &body, size)), whole, "{len} bytes in chunks of {size}");
        }
    }

    #[test]
    fn progress_counts_and_knows_the_size() {
        let mut d = Download::of(pack(true), T, &SMALL);
        assert_eq!(d.head(200, Some(30)), Step::More);
        d.chunk(&[0; 10]);
        assert_eq!(d.progress(), (10, Some(30)));
        d.chunk(&[0; 20]);
        assert_eq!(d.progress(), (30, Some(30)));
        let mut d = Download::of(text(), T, &SMALL);
        d.head(200, None);
        assert_eq!(d.chunk(&[0; 20]), Step::Stop);
        assert_eq!(d.progress(), (8, None));
    }

    #[test]
    fn failures_say_what_happened_and_the_first_one_counts() {
        let mut d = Download::of(text(), Duration::from_millis(2500), &SMALL);
        d.head(200, None);
        d.chunk(b"12");
        d.fail(Failure::Timeout);
        d.fail(Failure::Transport("reset".into()));
        assert_eq!(error(&said(d.finish())), "http: timed out after 2.5 s");
        let mut d = Download::of(text(), T, &SMALL);
        d.fail(Failure::Transport("connection reset".into()));
        assert_eq!(error(&said(d.finish())), "http: reading the response: connection reset");
        assert_eq!(error(&said(Download::of(text(), T, &SMALL).finish())), "http: no response");
        // Past the limit, later chunks and a second head change nothing.
        let mut d = Download::of(text(), T, &SMALL);
        d.head(200, None);
        assert_eq!(d.chunk(&[0; 9]), Step::Stop);
        assert_eq!(d.chunk(b"x"), Step::Stop);
        assert_eq!(d.head(200, None), Step::Stop);
        assert!(d.failed());
    }

    /// A Write the test can read back after the Download owns it.
    #[derive(Clone, Default)]
    struct Shared(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl Write for Shared {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_spooled_body_goes_to_the_driver_and_an_error_body_stays() {
        let file = Shared::default();
        let mut d = Download::of(pack(true), T, &SMALL).spool(Box::new(file.clone()));
        d.head(200, Some(40));
        for c in [7u8; 40].chunks(16) {
            d.chunk(c);
        }
        assert_eq!(said(d.finish()), json!({"spooled": 40, "status": 200}));
        assert_eq!(file.0.lock().unwrap().len(), 40);
        let file = Shared::default();
        let mut d = Download::of(pack(true), T, &SMALL).spool(Box::new(file.clone()));
        d.head(404, None);
        d.chunk(b"missing");
        assert_eq!(said(d.finish())["text"], "missing");
        assert!(file.0.lock().unwrap().is_empty());
        // A spool that can't be written to fails the download.
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("disk full"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut d = Download::of(pack(true), T, &SMALL).spool(Box::new(Full));
        d.head(200, None);
        assert_eq!(d.chunk(b"x"), Step::Stop);
        assert_eq!(error(&said(d.finish())), "http: keeping the response: disk full");
    }

    #[test]
    fn a_request_picks_its_kind_and_the_browser_keeps_smaller_game_packs() {
        let mut req = crate::Request { id: "1".into(), method: crate::Method::Get, url: "https://h.dev/".into(), body: None, form: false, headers: vec![], secrets: vec![], timeout: T, image: None, pack: None, release: None, public_only: false, beside: false, upload: None };
        assert_eq!(Download::new(&req, &SMALL).kind, Kind::Text);
        req.pack = Some(PackAsk { name: "farm".into(), hash: None, game: true, from: None, progress: Default::default() });
        let mut d = Download::new(&req, &Limits::BROWSER);
        d.head(200, None);
        assert_eq!(d.limit(), 64 << 20);
        let mut d = Download::new(&req, &Limits::DESKTOP);
        d.head(200, None);
        assert_eq!(d.limit(), crate::MAX_GAME_PACK);
        req.image = Some("tile".into());
        assert_eq!(Download::new(&req, &SMALL).kind, Kind::Image("tile".into()));
    }
}
