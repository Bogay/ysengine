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
        std::thread::spawn(move || reply(send(&req, &hooks)));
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

/// Send one request and wait for its answer (on a request's own thread,
/// which also decodes an image).
pub fn send(req: &Request, hooks: &HttpHooks) -> Answer {
    if let Some(ask) = req.pack.as_ref().filter(|a| a.game && a.hash.is_some())
        && let Some(v) = hooks.game_kept.and_then(|kept| kept(ask))
    {
        return v.into();
    }
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(req.timeout))
        .user_agent(format!("gay-engine/{}", crate::version::VERSION))
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(roots().clone()).build())
        .build();
    let agent: ureq::Agent = if req.public_only {
        ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::default(), PublicResolver::default())
    } else {
        config.into()
    };
    let result = if req.post {
        let upload = match &req.upload {
            Some(u) => match upload_body(u, &|handle| picked_bytes(hooks.picked, handle)) {
                Ok(b) => Some(b),
                Err(e) => return failed(e).into(),
            },
            None => None,
        };
        let kind = upload.as_ref().map_or(content_type(req), |(k, _)| k.as_str());
        let mut r = agent.post(&req.url).header("accept", "application/json").header("content-type", kind);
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
        let mut r = agent.get(&req.url).header("accept", accept);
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
        if config.proxy().is_some_and(|p| uri.host() == Some(p.host()) && uri.port_u16().unwrap_or(p.port()) == p.port()) {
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
