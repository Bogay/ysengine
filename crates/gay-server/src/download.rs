//! Files on their way out: a `blob-reply` read from its file in small parts as the client takes them,
//! a file of a folder `gay-server static` serves, read the same way, and a file of the `static:`
//! folder, whose bytes every reply shares.

use crate::asks::Ctx;
use crate::isolate::Reply;
use crate::server::{Answer, Part};
use bytes::Bytes;
use gay_server_core::blobs::reply_head;
use gay_server_core::files::StaticFile;
use serde_json::json;
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, OwnedSemaphorePermit};

/// The bytes read at once, and how many such parts wait to be sent.
const PART: u64 = 64 * 1024;
const WAITING: usize = 2;

/// Stored files on their way to one connection at once: over HTTP/2 a client may ask for many and
/// read none, and each has an open file and the parts that wait.
pub const AT_ONCE: usize = 16;

/// How long a client may take none of the bytes that wait for it.
pub const STALL: Duration = Duration::from_secs(120);

/// The answer that sends a file of the static folder.
pub fn static_file(reply: Reply, file: &StaticFile) -> Answer {
    let bytes = Bytes::from_owner(file.body.clone());
    let len = bytes.len() as u64;
    let (tx, rx) = mpsc::channel(1);
    let _ = tx.try_send(Ok(bytes));
    Answer { parts: Some(rx), len: Some(len), ..reply.into() }
}

/// A `blob-reply`: the stored file, with its ETag, a 304 or a range. For a HEAD (`head`) no file is
/// opened, and the answer has only the length. It keeps `place` until its body is sent or dropped.
pub async fn blob_reply(a: Answer, ctx: &Arc<Ctx>, req_headers: &[(String, String)], head: bool, place: Option<OwnedSemaphorePermit>) -> Answer {
    let key = a.reply.blob().unwrap_or_default().to_string();
    let (ctx, req_headers) = (ctx.clone(), req_headers.to_vec());
    let r = a.reply;
    let work = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let db = ctx.db.get()?;
        let Some(row) = ctx.db.blobs.row(db, &key)? else {
            return Ok((Reply::error(404, json!({"error": format!("no blob {key:?}")})), None, None));
        };
        let h = reply_head(&row.meta, &req_headers, r.status, &r.headers);
        let reply = Reply { status: h.status, headers: h.headers, body: Vec::new(), data: r.data, own_error: false };
        let Some((start, end)) = h.range else { return Ok((reply, None, None)) };
        let file = if head { None } else { Some(ctx.db.blobs.open(&row.meta.sha256, start, end)?) };
        Ok((reply, Some(end - start), file))
    });
    let (reply, len, file) = match work.await.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(v) => v,
        Err(e) => (Reply::error(500, json!({"error": format!("blob-reply: {e}")})), None, None),
    };
    Answer { reply, parts: len.map(|_| parts(file)), len, place, ..a }
}

/// The body of a reply that sends `file`, or for a HEAD none of it.
pub fn parts(file: Option<std::io::Take<std::fs::File>>) -> mpsc::Receiver<Part> {
    let (tx, rx) = mpsc::channel(WAITING);
    if let Some(file) = file {
        tokio::spawn(send(file, tx));
    }
    rx
}

/// Read `file` to its end, a part each time there is room for one. It stops when the client has
/// gone or takes nothing for [`STALL`].
async fn send(mut file: std::io::Take<std::fs::File>, tx: mpsc::Sender<Part>) {
    while file.limit() > 0 {
        let Ok(Ok(room)) = tokio::time::timeout(STALL, tx.reserve()).await else { return };
        let read = tokio::task::spawn_blocking(move || {
            let mut part = vec![0; file.limit().min(PART) as usize];
            file.read_exact(&mut part).map(|()| (file, Bytes::from(part)))
        });
        match read.await.unwrap_or_else(|e| Err(std::io::Error::other(e))) {
            Ok((f, part)) => {
                file = f;
                room.send(Ok(part));
            }
            Err(e) => return room.send(Err(e)),
        }
    }
}
