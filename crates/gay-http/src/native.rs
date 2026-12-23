//! Sending natively (feature `ureq`): a thread per request, the system's
//! certificates, and a resolver that keeps `public_only` requests off local addresses.

use super::*;

/// Each request on its own thread, through ureq. Its [`HttpHooks`] keep game
/// packages and read picked files.
#[derive(Debug, Clone, Copy, Default)]
pub struct Threads {
    pub hooks: HttpHooks,
}

impl Threads {
    pub fn new(hooks: HttpHooks) -> Threads {
        Threads { hooks }
    }
}

impl Transport for Threads {
    fn send(&self, req: Request, reply: Box<dyn FnOnce(Answer) + Send>) {
        let hooks = self.hooks;
        std::thread::spawn(move || {
            let began = std::time::Instant::now();
            let answer = send(&req, &hooks);
            reply(crate::release_answer(&req, &hooks, answer, began.elapsed()));
        });
    }
}

/// The certificates HTTPS answers may chain to: the system's, loaded once.
/// `SSL_CERT_FILE` and `SSL_CERT_DIR` replace the system store when set, as
/// for curl, git and the relay's `wss://`. With no system certificates at
/// all (a bare container), the Mozilla roots bundled with ureq.
pub(crate) fn roots() -> &'static ureq::tls::RootCerts {
    static ROOTS: std::sync::OnceLock<ureq::tls::RootCerts> = std::sync::OnceLock::new();
    ROOTS.get_or_init(|| {
        // Unreadable files in the store are skipped, as the relay does.
        let found = rustls_native_certs::load_native_certs();
        system_roots(found.certs.iter().map(|c| c.as_ref()))
    })
}

/// The roots from these system certificates (DER), or the Mozilla roots
/// when there are none.
pub(crate) fn system_roots<'a>(certs: impl Iterator<Item = &'a [u8]>) -> ureq::tls::RootCerts {
    let certs: Vec<_> = certs.map(|der| ureq::tls::Certificate::from_der(der).to_owned()).collect();
    if certs.is_empty() {
        ureq::tls::RootCerts::WebPki
    } else {
        ureq::tls::RootCerts::new_with_certs(&certs)
    }
}

/// The agent a request goes out through: no redirects, `timeout` for the
/// whole of it, and (for `public_only`) a resolver that skips local addresses.
fn agent(req: &Request, timeout: std::time::Duration) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(timeout))
        .user_agent(format!("gay-engine/{}", crate::version::VERSION))
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(roots().clone()).build())
        .build();
    if req.public_only {
        ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::default(), PublicResolver::default())
    } else {
        config.into()
    }
}

/// A game package's bytes by `Range` request, for an update that fetches
/// only what changed ([`HttpHooks::game_delta`]). Any answer but a 206 for
/// the bytes asked for is an error, and the package is downloaded whole.
struct Ranges<'a> {
    req: &'a Request,
    agent: ureq::Agent,
    /// The request's `timeout`, for the time spent on the network: the range
    /// requests, the DID document, then the whole download if the update fails.
    budget: NetBudget,
    /// What the first answer said of the package: every later part must be of it.
    package: range::Package,
}

/// A `Content-Range`: first byte, last byte, size.
type Span = (u64, u64, u64);

impl Ranges<'_> {
    /// One range request: `spec` is the `bytes=` value; `most` the most bytes
    /// it may give. The answer's `Content-Range` (first, last, size) and bytes.
    fn get(&mut self, spec: String, most: u64) -> Result<(Span, Vec<u8>), String> {
        let started = std::time::Instant::now();
        let out = self.ask(spec, most);
        self.budget.spent += started.elapsed();
        out
    }

    fn ask(&mut self, spec: String, most: u64) -> Result<(Span, Vec<u8>), String> {
        let left = self.budget.left();
        if left.is_zero() {
            return Err(format!("timed out after {} s", self.req.timeout.as_secs_f64()));
        }
        let mut r = self.agent.get(&self.req.url).header("accept", "application/zip,application/octet-stream").header("range", format!("bytes={spec}"));
        for (k, v) in &self.req.headers {
            r = r.header(k, v);
        }
        if let Some(tag) = &self.package.etag {
            r = r.header("if-range", tag);
        }
        let mut resp = r.config().timeout_global(Some(left)).build().call().map_err(|e| explain(e.to_string()))?;
        let header = |k: &str| resp.headers().get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
        let (range, etag) = (header("content-range"), header("etag"));
        let got = self.package.answer(resp.status().as_u16(), range.as_deref(), etag.as_deref())?;
        if got.1 - got.0 + 1 > most {
            return Err(format!("the server would send {} bytes, more than the {most} asked for", got.1 - got.0 + 1));
        }
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(resp.body_mut().as_reader(), most + 1), &mut bytes).map_err(|e| format!("reading the response: {e}"))?;
        if bytes.len() as u64 != got.1 - got.0 + 1 || bytes.len() as u64 > most {
            return Err("the bytes are not the range the server said".into());
        }
        Ok((got, bytes))
    }
}

impl RangeRead for Ranges<'_> {
    fn tail(&mut self, n: u64) -> Result<(u64, Vec<u8>), String> {
        let ((_, last, size), bytes) = self.get(format!("-{n}"), n)?;
        if last + 1 != size {
            return Err("the server's range doesn't end at the end".into());
        }
        Ok((size, bytes))
    }

    fn range(&mut self, start: u64, end: u64) -> Result<Vec<u8>, String> {
        let ((first, last, _), bytes) = self.get(format!("{start}-{}", end - 1), end - start)?;
        if (first, last + 1) != (start, end) {
            return Err("the server gave other bytes than asked for".into());
        }
        Ok(bytes)
    }

    fn left(&self) -> Option<std::time::Duration> {
        Some(self.budget.left())
    }

    fn spend(&mut self, d: std::time::Duration) {
        self.budget.spent += d;
    }
}

/// Send one request and wait for its answer (on a request's own thread,
/// which also decodes an image).
pub fn send(req: &Request, hooks: &HttpHooks) -> Answer {
    send_reading(req, hooks, &|handle| picked_bytes(hooks.picked, handle))
}

/// [`send`], with the files of an upload read by `read` (a gay-server app's
/// come from its stored files).
pub fn send_reading(req: &Request, hooks: &HttpHooks, read: ReadPicked<'_>) -> Answer {
    if let Some(ask) = req.pack.as_ref().filter(|a| a.game && a.hash.is_some())
        && let Some(v) = hooks.game_kept.and_then(|kept| kept(ask))
    {
        return v.into();
    }
    let mut budget = NetBudget::new(req.timeout);
    // A game package that updates a kept one: only what changed, by ranges.
    if let Some(ask) = req.pack.as_ref().filter(|a| a.game && a.hash.is_some() && a.from.is_some())
        && req.method == Method::Get
        && let Some(delta) = hooks.game_delta
    {
        let mut src = Ranges { req, agent: agent(req, req.timeout), budget, package: Default::default() };
        if let Some(v) = delta(&mut src, ask) {
            return v.into();
        }
        budget = src.budget;
    }
    // `timeout` covers every request: a whole download after a delta gets what
    // its network time left (checking and writing files took none of it).
    let left = budget.left();
    if left.is_zero() {
        return failed(format!("timed out after {} s", req.timeout.as_secs_f64())).into();
    }
    let agent = agent(req, left);
    let result = if req.method.has_body() {
        let upload = match &req.upload {
            Some(u) => match upload_body(u, read) {
                Ok(b) => Some(b),
                Err(e) => return failed(e).into(),
            },
            None => None,
        };
        let kind = upload.as_ref().map_or(content_type(req), |(k, _)| k.as_str());
        let start = match req.method {
            Method::Put => agent.put(&req.url),
            Method::Patch => agent.patch(&req.url),
            _ => agent.post(&req.url),
        };
        let mut r = start.header("accept", "application/json").header("content-type", kind);
        for (k, v) in &req.headers {
            r = r.header(k, v);
        }
        match &upload {
            Some((_, bytes)) => r.send(&bytes[..]),
            None => r.send(req.body.as_deref().unwrap_or("null")),
        }
    } else {
        let accept = if req.image.is_some() {
            "image/png,image/jpeg"
        } else if req.pack.is_some() {
            "application/zip,application/octet-stream"
        } else {
            "application/json"
        };
        let start = if req.method == Method::Delete { agent.delete(&req.url) } else { agent.get(&req.url) };
        let mut r = start.header("accept", accept);
        for (k, v) in &req.headers {
            r = r.header(k, v);
        }
        r.call()
    };
    match result {
        Ok(mut resp) => {
            let status = resp.status().as_u16();
            let length = resp.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
            let mut dl = Download::new(req, &Limits::DESKTOP);
            let game = req.pack.as_ref().filter(|a| a.game && (200..300).contains(&status));
            let keep = match game {
                Some(_) => match hooks.game_pack {
                    Some(keep) => Some(keep),
                    None => return failed("game packages can't be loaded here").into(),
                },
                None => None,
            };
            if keep.is_some() {
                // The keeper writes the package to disk itself, as it reads it.
                dl = dl.spool(Box::new(std::io::sink()));
            }
            if dl.head(status, length) == Step::Stop {
                return dl.finish().answer();
            }
            let mut body = download::Metered { body: resp.body_mut().as_reader(), dl, progress: game.map(|a| a.progress.clone()) };
            if let (Some(keep), Some(ask)) = (keep, game) {
                body.show();
                let v = keep(&mut body, ask, status);
                return if body.dl.failed() { body.dl.finish().answer() } else { v.into() };
            }
            let mut buf = vec![0u8; 64 << 10];
            while std::io::Read::read(&mut body, &mut buf).is_ok_and(|n| n > 0) {}
            body.dl.finish().answer()
        }
        Err(err) => failed(explain(err.to_string())).into(),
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

/// PUT `file` as the whole body, read from the disk as it goes out, to a
/// checked `put` request's url with its headers (`gay script`'s `upload-file`).
/// The request's `Content-Length` is `size`, what the file has now.
pub fn send_file(req: &Request, file: std::fs::File, size: u64, kind: &str) -> Answer {
    let mut r = agent(req, req.timeout).put(&req.url).header("accept", "application/json").header("content-type", kind).header("content-length", size.to_string());
    // A server that refuses a big file (too large, a bad token) says so
    // before it is sent; one that doesn't know the header costs a second.
    if size > EXPECT_ABOVE {
        r = r.header("expect", "100-continue");
    }
    for (k, v) in &req.headers {
        r = r.header(k, v);
    }
    match r.send(ureq::SendBody::from_owned_reader(Exactly { file, left: size })) {
        Ok(mut resp) => {
            let length = resp.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
            let mut dl = Download::new(req, &Limits::DESKTOP);
            if dl.head(resp.status().as_u16(), length) == Step::Stop {
                return dl.finish().answer();
            }
            let mut body = download::Metered { body: resp.body_mut().as_reader(), dl, progress: None };
            let mut buf = vec![0u8; 64 << 10];
            while std::io::Read::read(&mut body, &mut buf).is_ok_and(|n| n > 0) {}
            body.dl.finish().answer()
        }
        // The server answered and hung up while the file was still going out.
        Err(ureq::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted) => {
            failed(format!("the server closed the connection before the whole file was sent ({size} bytes; it may take only smaller ones): {e}")).into()
        }
        Err(err) => failed(explain(err.to_string())).into(),
    }
}

/// Resolves names as ureq does, then drops this machine's and its network's
/// addresses ([`local_ip`]): a sandboxed game's request can't reach them
/// through a name that points there.
#[derive(Debug, Default)]
pub(crate) struct PublicResolver(ureq::unversioned::resolver::DefaultResolver);

impl ureq::unversioned::resolver::Resolver for PublicResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let mut all = self.0.resolve(uri, config, timeout)?;
        // The proxy the player set up (HTTPS_PROXY) is theirs to point
        // anywhere; behind one, the request's own name was checked as
        // written (`Http::public`) and the proxy resolves it.
        let uri_port = uri.port_u16().or_else(|| match uri.scheme_str() {
            Some("https") => Some(443),
            Some("http") => Some(80),
            _ => None,
        });
        if config.proxy().is_some_and(|p| uri.host() == Some(p.host()) && uri_port == Some(p.port())) {
            return Ok(all);
        }
        let mut kept = 0;
        for i in 0..all.len() {
            if !local_ip(&all[i].ip()) {
                all.swap(kept, i);
                kept += 1;
            }
        }
        all.truncate(kept);
        if all.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(all)
    }
}

/// Say what to do when no trusted certificate vouches for the server.
pub(crate) fn explain(msg: String) -> String {
    if msg.contains("invalid peer certificate") {
        format!("{msg} (no trusted certificate vouches for this server; behind a TLS-inspecting proxy, trust its CA in the system store or set SSL_CERT_FILE to a PEM file with it)")
    } else {
        msg
    }
}
