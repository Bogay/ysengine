//! What `gay script`'s `fetch` and `upload-file` send (docs/scripts.md): a
//! request checked as a server app's is, and more that only a person's own
//! tool may do: HEAD and OPTIONS, a body of any text or a file by its path, a
//! cookie header, the answer's headers, and its bytes kept in a file.

use super::*;
use std::io::{Read, Write};

/// The body of a script's request that isn't JSON or a form.
#[derive(Debug, Clone, PartialEq)]
pub enum RawBody {
    /// `"text" t`: sent as it is.
    Text(String),
    /// `"file" path`: the file's bytes.
    File(String),
}

/// A checked request of a script's.
#[derive(Debug)]
pub struct ScriptRequest {
    pub req: Request,
    pub raw: Option<RawBody>,
    /// The raw body's content type (`"type"`), if the script gave one.
    pub kind: Option<String>,
    /// `"as" "file" "to" path`: where a 2xx answer's bytes go.
    pub to: Option<String>,
}

/// Check a script's `fetch`, whose host `allow` lists already.
pub fn check_script(e: &Value, allow: &[String]) -> Result<ScriptRequest, Value> {
    let mut e = e.clone();
    let Some(m) = e.as_object_mut() else { return Err(failed("fetch wants {\"url\" ..}")) };
    let mut take = |k: &str| m.remove(k).filter(|v| !v.is_null());
    let raw = match (take("text"), take("file")) {
        (None, None) => None,
        (Some(Value::String(t)), None) => Some(RawBody::Text(t)),
        (None, Some(Value::String(p))) if !p.is_empty() => Some(RawBody::File(p)),
        (Some(_), Some(_)) => return Err(failed("a request sends one of body, text, form, file or multipart")),
        (Some(other), None) => return Err(failed(format!("\"text\" wants text, not {other}"))),
        (_, Some(other)) => return Err(failed(format!("\"file\" wants a path, not {other}"))),
    };
    let kind = match (&raw, take("type")) {
        (None, Some(_)) => return Err(failed("\"type\" goes with \"text\" or \"file\" (a JSON or form body's type is set already)")),
        (_, t) => type_of(t.as_ref(), "the body's")?,
    };
    let to = match (take("as"), take("to")) {
        (None, None) => None,
        (Some(Value::String(a)), Some(Value::String(p))) if a == "file" && !p.is_empty() => Some(p),
        _ => return Err(failed("to keep the answer's bytes, give \"as\" \"file\" and \"to\" with the file's path")),
    };
    if raw.is_some() && ["body", "form", "multipart"].iter().any(|k| m.get(*k).is_some_and(|v| !v.is_null())) {
        return Err(failed("a request sends one of body, text, form, file or multipart"));
    }
    // A cookie is the engine's or the page's to send for a game; a script has neither.
    let mut cookies = Vec::new();
    if let Some(Value::Object(h)) = m.get_mut("headers") {
        for name in h.keys().filter(|k| k.eq_ignore_ascii_case("cookie")).cloned().collect::<Vec<_>>() {
            match h.remove(&name) {
                Some(Value::String(v)) if !v.contains(['\r', '\n']) => cookies.push((name, v)),
                _ => return Err(failed(format!("bad header {name:?}"))),
            }
        }
    }
    let mut req = check_methods(&e, allow, Method::SCRIPT)?;
    if raw.is_some() {
        if !req.method.has_body() {
            return Err(failed(format!("a {} has no body (use post)", req.method.word())));
        }
        req.body = None;
    }
    if !req.secrets.is_empty() {
        return Err(failed("scripts have no stored secrets (put the header's text itself)"));
    }
    req.headers.extend(cookies);
    Ok(ScriptRequest { req, raw, kind, to })
}

/// A body ready to go out.
pub struct Outgoing {
    pub body: ureq::SendBody<'static>,
    pub kind: String,
    /// Its `Content-Length`: what a file had when it was opened.
    pub size: u64,
}

impl Outgoing {
    pub fn bytes(bytes: Vec<u8>, kind: &str) -> Outgoing {
        let size = bytes.len() as u64;
        Outgoing { body: ureq::SendBody::from_owned_reader(std::io::Cursor::new(bytes)), kind: kind.into(), size }
    }

    /// `file`, read from the disk as it goes out; `size` is what it has now.
    pub fn file(file: std::fs::File, size: u64, kind: &str) -> Outgoing {
        Outgoing { body: ureq::SendBody::from_owned_reader(Exactly { file, left: size }), kind: kind.into(), size }
    }
}

/// A file above this many bytes asks the server first (`Expect: 100-continue`), as curl does.
const EXPECT_ABOVE: u64 = 1 << 20;

/// A file's first bytes, as many as it had when the request was made: what
/// it gained since is left out, and one that got shorter is an error (the
/// request would wait for the rest until it timed out).
struct Exactly {
    file: std::fs::File,
    left: u64,
}

impl std::io::Read for Exactly {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let most = buf.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        if most == 0 {
            return Ok(0);
        }
        let n = self.file.read(&mut buf[..most])?;
        if n == 0 {
            return Err(std::io::Error::other("the file got shorter while it was sent"));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// Send a script's request, with `body` in place of the request's own when
/// there is one. A 2xx answer's bytes go to `to` when given: the answer then has
/// `"size"` in place of the body. Every answer that came has `"headers"`, by
/// lower-case name: text, or a list for one that came more than once.
pub fn send_script(req: &Request, body: Option<Outgoing>, to: Option<Box<dyn Write + Send>>) -> Value {
    let mut resp = match start(req, body, if to.is_some() { "*/*" } else { "application/json" }, &agent(req, req.timeout)) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let status = resp.status().as_u16();
    let headers = answer_headers(resp.headers());
    // A HEAD's content-length is of the body it leaves out.
    let length = resp.headers().get("content-length").filter(|_| req.method != Method::Head).and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    let kind = if to.is_some() { Kind::File } else { Kind::Text };
    let mut dl = Download::of(kind, req.timeout, &Limits::DESKTOP);
    if let Some(to) = to {
        dl = dl.spool(to);
    }
    if dl.head(status, length) == Step::More {
        let mut body = download::Metered { body: resp.body_mut().as_reader(), dl, progress: None };
        let mut buf = vec![0u8; 64 << 10];
        while body.read(&mut buf).is_ok_and(|n| n > 0) {}
        dl = body.dl;
    }
    let mut answer = match dl.finish() {
        Done::Spooled { status, size } => json!({"ok": true, "status": status, "size": size}),
        done => done.answer().value,
    };
    if let Some(m) = answer.as_object_mut() {
        m.insert("headers".into(), headers);
    }
    answer
}

/// The text of an answer, piece by piece as it comes ([`open_stream`]). Dropped, it
/// closes the connection, also while a piece is waited for.
pub struct Pieces {
    agent: ureq::Agent,
    texts: std::sync::mpsc::Receiver<Result<String, String>>,
}

impl Pieces {
    /// The next piece: None when nothing came within `wait`. Err when the answer is over, with
    /// why if it broke off ("" at its end).
    pub fn next(&self, wait: std::time::Duration) -> Result<Option<String>, String> {
        use std::sync::mpsc::RecvTimeoutError::{Disconnected, Timeout};
        match self.texts.recv_timeout(wait) {
            Ok(piece) => piece.map(Some),
            Err(Timeout) => Ok(None),
            Err(Disconnected) => Err(String::new()),
        }
    }
}

impl Drop for Pieces {
    fn drop(&mut self) {
        self.agent.clone().shutdown();
    }
}

/// Pieces of a stream kept for a script that doesn't ask for them; past this the server waits.
const PIECES_WAITING: usize = 256;

/// Send a script's request and answer as soon as the headers are there: the body comes
/// as [`Pieces`]. The request's `timeout` is for the headers; the body may take any time.
pub fn open_stream(req: &Request, body: Option<Outgoing>) -> (Value, Option<Pieces>) {
    let config = config().timeout_connect(Some(req.timeout)).timeout_recv_response(Some(req.timeout)).build();
    let agent: ureq::Agent = config.into();
    let resp = match start(req, body, "*/*", &agent) {
        Ok(r) => r,
        Err(e) => return (e, None),
    };
    let status = resp.status().as_u16();
    let answer = json!({"ok": (200..300).contains(&status), "status": status, "headers": answer_headers(resp.headers())});
    let (give, texts) = std::sync::mpsc::sync_channel(PIECES_WAITING);
    std::thread::spawn(move || {
        let mut body = resp.into_body().into_reader();
        let (mut buf, mut rest) = (vec![0u8; 64 << 10], Vec::new());
        loop {
            let piece = match body.read(&mut buf) {
                Ok(0) if rest.is_empty() => return,
                Ok(0) => Ok(String::from_utf8_lossy(&std::mem::take(&mut rest)).into_owned()),
                Ok(n) => {
                    rest.extend_from_slice(&buf[..n]);
                    Ok(whole_text(&mut rest))
                }
                Err(e) => Err(explain(e.to_string())),
            };
            let over = piece.is_err();
            if piece.as_ref().is_ok_and(String::is_empty) {
                continue;
            }
            if give.send(piece).is_err() || over {
                return;
            }
        }
    });
    (answer, Some(Pieces { agent, texts }))
}

/// Take the text out of `bytes`, all but a character at the end that isn't whole yet.
fn whole_text(bytes: &mut Vec<u8>) -> String {
    let end = match std::str::from_utf8(bytes) {
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        _ => bytes.len(),
    };
    let rest = bytes.split_off(end);
    String::from_utf8_lossy(&std::mem::replace(bytes, rest)).into_owned()
}

/// Send the request, with `body` in place of its own when there is one, and wait for the headers.
fn start(req: &Request, body: Option<Outgoing>, accept: &str, agent: &ureq::Agent) -> Result<ureq::http::Response<ureq::Body>, Value> {
    let body = match (body, &req.upload, &req.body) {
        (Some(b), ..) => Some(b),
        (None, Some(u), _) => match upload_body(u, &|h| Err(format!("no stored file {h:?} in a script"))) {
            Ok((kind, bytes)) => Some(Outgoing::bytes(bytes, &kind)),
            Err(e) => return Err(failed(e)),
        },
        (None, None, Some(text)) => Some(Outgoing::bytes(text.clone().into_bytes(), content_type(req))),
        (None, None, None) => None,
    };
    let size = body.as_ref().map(|b| b.size);
    let mut r = ureq::http::Request::builder().method(req.method.name()).uri(&req.url);
    if !req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("accept")) {
        r = r.header("accept", accept);
    }
    if let Some(b) = &body {
        r = r.header("content-type", &b.kind).header("content-length", b.size.to_string());
        // A server that refuses a big file (too large, a bad token) says so
        // before it is sent; one that doesn't know the header costs a second.
        if b.size > EXPECT_ABOVE {
            r = r.header("expect", "100-continue");
        }
    }
    for (k, v) in &req.headers {
        r = r.header(k, v);
    }
    let request = match r.body(body.map_or_else(ureq::SendBody::none, |b| b.body)) {
        Ok(r) => r,
        Err(e) => return Err(failed(e)),
    };
    match agent.run(request) {
        Ok(r) => Ok(r),
        // The server answered and hung up while the body was still going out.
        Err(ureq::Error::Io(e))
            if size.is_some() && matches!(e.kind(), std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted) =>
        {
            let size = size.unwrap_or(0);
            Err(failed(format!("the server closed the connection before the whole file was sent ({size} bytes; it may take only smaller ones): {e}")))
        }
        Err(e) => Err(failed(explain(e.to_string()))),
    }
}

fn answer_headers(headers: &ureq::http::HeaderMap) -> Value {
    let mut out = Map::new();
    for name in headers.keys() {
        let mut all: Vec<Value> = headers.get_all(name).iter().map(|v| String::from_utf8_lossy(v.as_bytes()).into()).collect();
        let one = if all.len() == 1 { all.remove(0) } else { Value::Array(all) };
        out.insert(name.as_str().into(), one);
    }
    Value::Object(out)
}
