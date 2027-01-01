//! `gay-server static <folder>`: the files of a folder over HTTP, with no app: a web export or
//! a generated site on this machine. Each file is read from disk when it is asked for, so the
//! folder can be any size and a changed file shows at once. Paths mean what they do in an app's
//! `static:` folder ([`resolve`]).

use crate::download;
use crate::isolate::Reply;
use crate::server::{guarded, respond, Answer, Body, HEADER_TIMEOUT};
use gay_server_core::blobs::file_head;
use gay_server_core::files::{content_type, hidden, redirect, resolve, Found, DEFAULT_CACHE};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioTimer;
use serde_json::Value as Json;
use std::convert::Infallible;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// A folder being served, until it is dropped.
pub struct Serving {
    pub addr: SocketAddr,
    rt: tokio::runtime::Runtime,
}

impl Serving {
    /// Serve until the process is stopped.
    pub fn wait(self) -> ! {
        self.rt.block_on(std::future::pending())
    }
}

/// Serve the files of `dir` on `host:port` (port 0: a free one).
pub fn start(dir: &Path, host: &str, port: u16, quiet: bool) -> Result<Serving, String> {
    let md = std::fs::metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !md.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| e.to_string())?;
    let listener = rt.block_on(tokio::net::TcpListener::bind((host, port))).map_err(|e| format!("listening on {host}:{port}: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    rt.spawn(accept(listener, dir.into(), quiet));
    Ok(Serving { addr, rt })
}

async fn accept(listener: tokio::net::TcpListener, dir: Arc<Path>, quiet: bool) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            // Out of file descriptors, say: wait rather than spin.
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let dir = dir.clone();
        tokio::spawn(async move {
            let svc = service_fn(move |req| handle(req, dir.clone(), quiet));
            let mut b = hyper::server::conn::http1::Builder::new();
            b.timer(TokioTimer::new()).header_read_timeout(HEADER_TIMEOUT);
            let _ = b.serve_connection(guarded(stream), svc).await;
        });
    }
}

async fn handle(req: Request<Incoming>, dir: Arc<Path>, quiet: bool) -> Result<Response<Body>, Infallible> {
    let t0 = Instant::now();
    let method = req.method().as_str().to_string();
    let target = req.uri().path_and_query().map(|p| p.as_str().to_string()).unwrap_or_else(|| "/".into());
    let head = method == "HEAD";
    let a = if head || method == "GET" {
        let headers: Vec<(String, String)> = req.headers().iter().map(|(k, v)| (k.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
        let path = target.clone();
        tokio::task::spawn_blocking(move || find(&dir, &path, &headers)).await.unwrap_or_else(|e| Err(std::io::Error::other(e)))
    } else {
        Ok((Reply { headers: vec![("allow".into(), "GET, HEAD".into())], ..text(405, "only GET and HEAD") }, None))
    };
    let (reply, file) = a.unwrap_or_else(|e| (text(500, &format!("reading the file: {e}")), None));
    let len = file.as_ref().map(|f| f.limit());
    let bytes = if head { 0 } else { len.map_or(reply.body.len(), |n| n as usize) };
    let done = crate::log::Done { id: "", method: &method, target: &target, status: reply.status, ms: t0.elapsed().as_secs_f64() * 1000.0, asks: 0, bytes: Some(bytes), log: Vec::new() };
    crate::log::request(done, quiet);
    let parts = file.map(|f| download::parts((!head).then_some(f)));
    Ok(respond(Answer { parts, len, ..reply.into() }, head, &[]))
}

/// The reply for a GET of `target`, and the part of the file to send.
fn find(dir: &Path, target: &str, headers: &[(String, String)]) -> std::io::Result<(Reply, Option<std::io::Take<File>>)> {
    let path = match resolve(target, |p| on_disk(dir, p).is_some_and(|f| f.is_file())) {
        None => return Ok((text(404, "no such file"), None)),
        Some(Found::Folder(to)) => return Ok((redirect(&to), None)),
        Some(Found::File(p)) => p,
    };
    let Some(file) = on_disk(dir, &path) else { return Ok((text(404, "no such file"), None)) };
    let mut file = File::open(file)?;
    let md = file.metadata()?;
    // Its size and time, not a hash: a big file isn't read only to say that it is the same.
    let changed = md.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default();
    let etag = format!("\"{:x}-{:x}\"", md.len(), changed.as_nanos());
    let h = file_head(md.len(), content_type(&path), Some(etag), headers, 200, vec![("cache-control".into(), DEFAULT_CACHE.into())]);
    let part = match h.range {
        None => None,
        Some((start, end)) => {
            file.seek(SeekFrom::Start(start))?;
            Some(file.take(end - start))
        }
    };
    Ok((Reply { status: h.status, headers: h.headers, body: Vec::new(), data: Json::Null, own_error: false }, part))
}

/// Where a URL path is on disk; None for a hidden file, and for a part that isn't one plain name
/// there (`C:` on Windows would leave the folder).
fn on_disk(dir: &Path, path: &str) -> Option<PathBuf> {
    let mut out = dir.to_path_buf();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        let mut names = Path::new(part).components();
        let plain = matches!((names.next(), names.next()), (Some(Component::Normal(n)), None) if n == part);
        if !plain || hidden(part) {
            return None;
        }
        out.push(part);
    }
    Some(out)
}

fn text(status: u16, body: &str) -> Reply {
    Reply { status, headers: vec![("content-type".into(), "text/plain; charset=utf-8".into())], body: format!("{body}\n").into(), data: Json::Null, own_error: false }
}
