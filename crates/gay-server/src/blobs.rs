//! The `blob` ask natively (gay-server-core's blobs module checks it): files
//! in a folder (app.yaml `blobs:`, `.data/blobs/` by default) and their
//! key, size, type and hash in the app's SQLite file (table `_blobs`).
//!
//! Files are kept by content: `<folder>/<first 2 hex of sha256>/<the rest>`,
//! so two keys with the same bytes share one file, keys can't clash with
//! the file system (`a` beside `a/b`, `A` and `a` on a case-insensitive
//! disk, keys longer than a file name), and a key's file is replaced by a
//! rename. Back up the folder and the database together.

use crate::storage::Store;
use bytes::Bytes;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use gay_server_core::asks::failed;
use gay_server_core::blobs::{missing, read_answer, read_span, upload, Ask, Meta, Source};
use gay_server_core::request::Upload;

/// A request's uploads: its body and where each upload is in it. Kept while
/// the request lasts, for `blob put` and `read-upload`.
#[derive(Debug, Default)]
pub struct Uploads {
    pub body: Bytes,
    pub list: Vec<Upload>,
}

/// The default content type of text kept with `blob-put-text`.
pub const TEXT_TYPE: &str = "text/plain; charset=utf-8";

pub struct Folder {
    dir: PathBuf,
    /// Puts and deletes, so a file shared by two keys is never removed
    /// while a put still needs it.
    lock: Mutex<()>,
}

/// A stored blob's row.
pub struct Row {
    pub meta: Meta,
    pub updated: i64,
}

impl Folder {
    pub fn new(dir: PathBuf) -> Folder {
        Folder { dir, lock: Mutex::new(()) }
    }

    fn file(&self, sha256: &str) -> PathBuf {
        self.dir.join(&sha256[..2]).join(&sha256[2..])
    }

    /// A key's row.
    pub fn row(&self, db: &Store, key: &str) -> Result<Option<Row>, String> {
        db.with(|c| {
            c.query_row("SELECT size, type, sha256, updated FROM _blobs WHERE key = ?1", [key], |r| {
                Ok(Row { meta: Meta { size: r.get::<_, i64>(0)? as u64, content_type: r.get(1)?, sha256: r.get(2)? }, updated: r.get(3)? })
            })
            .optional()
            .map_err(|e| e.to_string())
        })?
    }

    /// A stored file, to read bytes `start..end` of.
    pub fn open(&self, sha256: &str, start: u64, end: u64) -> Result<std::io::Take<std::fs::File>, String> {
        let path = self.file(sha256);
        let failed = |e: std::io::Error| format!("{}: {e}", path.display());
        let mut f = std::fs::File::open(&path).map_err(failed)?;
        if f.metadata().map_err(failed)?.len() < end {
            return Err(format!("{}: shorter than its row says", path.display()));
        }
        f.seek(SeekFrom::Start(start)).map_err(failed)?;
        Ok(f.take(end - start))
    }

    /// Bytes `start..end` of a stored file.
    pub fn read(&self, sha256: &str, start: u64, end: u64) -> Result<Vec<u8>, String> {
        let mut out = vec![0; (end - start) as usize];
        self.open(sha256, start, end)?.read_exact(&mut out).map_err(|e| e.to_string())?;
        Ok(out)
    }

    /// Do a blob ask. `cap`: limits.body-kb in bytes (text and reads).
    pub fn perform(&self, ask: Ask, db: &Store, up: Option<&Uploads>, cap: usize, now_ms: u64) -> Value {
        self.run(ask, db, up, cap, now_ms).unwrap_or_else(|e| failed(format!("blob: {e}")))
    }

    fn run(&self, ask: Ask, db: &Store, up: Option<&Uploads>, cap: usize, now_ms: u64) -> Result<Value, String> {
        Ok(match ask {
            Ask::Put { key, from, content_type } => {
                let (bytes, sha256, ct): (&[u8], String, String) = match &from {
                    Source::Upload(h) => {
                        let Some(up) = up else { return Ok(failed(format!("no upload {h:?}: only a request's own asks can keep its uploads"))) };
                        let u = match upload(&up.list, h) {
                            Ok(u) => u,
                            Err(a) => return Ok(a),
                        };
                        (&up.body[u.start..u.end], u.sha256.clone(), content_type.unwrap_or_else(|| u.content_type.clone()))
                    }
                    Source::Text(t) => {
                        if t.len() > cap {
                            return Ok(failed(format!("blob put: the text is more than {} KB (limits.body-kb)", cap >> 10)));
                        }
                        (t.as_bytes(), gay_server_core::crypto::sha256_hex(t.as_bytes()), content_type.unwrap_or_else(|| TEXT_TYPE.into()))
                    }
                    Source::Bytes(b) => {
                        if b.len() > cap {
                            return Ok(failed(format!("blob put: more than {} KB (limits.body-kb)", cap >> 10)));
                        }
                        (b, gay_server_core::crypto::sha256_hex(b), content_type.unwrap_or_else(|| "application/octet-stream".into()))
                    }
                };
                let _held = self.lock.lock().unwrap();
                let path = self.file(&sha256);
                if !path.is_file() {
                    let parent = path.parent().expect("a blob file has a folder");
                    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
                    let tmp = parent.join(format!(".tmp-{}-{}", std::process::id(), &sha256[2..18]));
                    let mut f = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
                    f.write_all(bytes).and_then(|_| f.sync_all()).map_err(|e| format!("{}: {e}", tmp.display()))?;
                    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
                }
                let old = self.row(db, &key)?.map(|r| r.meta.sha256);
                db.with(|c| {
                    c.execute(
                        "INSERT OR REPLACE INTO _blobs (key, size, type, sha256, updated) VALUES (?1, ?2, ?3, ?4, ?5)",
                        rusqlite::params![key, bytes.len() as i64, ct, sha256, now_ms as i64],
                    )
                    .map_err(|e| e.to_string())
                })??;
                if let Some(old) = old.filter(|o| *o != sha256) {
                    self.forget(db, &old)?;
                }
                json!({"ok": true, "key": key, "size": bytes.len(), "sha256": sha256})
            }
            Ask::Head(key) => match self.row(db, &key)? {
                Some(r) => json!({"ok": true, "size": r.meta.size, "type": r.meta.content_type, "sha256": r.meta.sha256, "updated": r.updated}),
                None => missing(&key),
            },
            Ask::Hash(key) => match self.row(db, &key)? {
                Some(r) => {
                    let path = self.file(&r.meta.sha256);
                    let mut f = std::fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                    let mut h = Sha256::new();
                    let size = std::io::copy(&mut f, &mut h).map_err(|e| format!("{}: {e}", path.display()))?;
                    json!({"ok": true, "sha256": h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>(), "size": size})
                }
                None => missing(&key),
            },
            Ask::List { prefix, after, limit } => {
                let mut keys: Vec<String> = db.with(|c| -> Result<Vec<String>, String> {
                    let mut st = c
                        .prepare("SELECT key FROM _blobs WHERE substr(key, 1, length(?1)) = ?1 AND key > ?2 ORDER BY key LIMIT ?3")
                        .map_err(|e| e.to_string())?;
                    let rows = st
                        .query_map(rusqlite::params![prefix, after.unwrap_or_default(), limit as i64 + 1], |r| r.get(0))
                        .map_err(|e| e.to_string())?;
                    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
                })??;
                let next = if keys.len() > limit {
                    keys.truncate(limit);
                    keys.last().cloned()
                } else {
                    None
                };
                json!({"ok": true, "keys": keys, "next": next})
            }
            Ask::Delete(key) => {
                let _held = self.lock.lock().unwrap();
                match self.row(db, &key)? {
                    None => json!({"ok": true, "deleted": false}),
                    Some(r) => {
                        db.with(|c| c.execute("DELETE FROM _blobs WHERE key = ?1", [&key]).map_err(|e| e.to_string()))??;
                        self.forget(db, &r.meta.sha256)?;
                        json!({"ok": true, "deleted": true})
                    }
                }
            }
            Ask::Text(key) => match self.row(db, &key)? {
                None => missing(&key),
                Some(r) if r.meta.size > cap as u64 => failed(format!("blob text: {key:?} is more than {} KB (limits.body-kb); read it in parts", cap >> 10)),
                Some(r) => match String::from_utf8(self.read(&r.meta.sha256, 0, r.meta.size)?) {
                    Ok(t) => json!({"ok": true, "text": t}),
                    Err(_) => failed(format!("blob text: {key:?} is not UTF-8")),
                },
            },
            Ask::Read { key, start, end } => match self.row(db, &key)? {
                None => missing(&key),
                Some(r) => {
                    let (s, e) = read_span(start, end, r.meta.size, cap);
                    read_answer(&self.read(&r.meta.sha256, s, e)?, s, r.meta.size)
                }
            },
            Ask::ReadUpload { handle, start, end } => {
                let Some(up) = up else { return Ok(failed(format!("no upload {handle:?}: only a request's own asks can read its uploads"))) };
                let u = match upload(&up.list, &handle) {
                    Ok(u) => u,
                    Err(a) => return Ok(a),
                };
                let size = (u.end - u.start) as u64;
                let (s, e) = read_span(start, end, size, cap);
                read_answer(&up.body[u.start + s as usize..u.start + e as usize], s, size)
            }
            Ask::Package { handle, did } => {
                let Some(up) = up else { return Ok(failed(format!("no upload {handle:?}: only a request's own asks can check its uploads"))) };
                match upload(&up.list, &handle) {
                    Ok(u) => gay_server_core::gaypkg::check(&up.body[u.start..u.end], did.as_ref()),
                    Err(a) => a,
                }
            }
            Ask::Creation(handle) => {
                let Some(up) = up else { return Ok(failed(format!("no upload {handle:?}: only a request's own asks can check its uploads"))) };
                match upload(&up.list, &handle) {
                    Ok(u) => gay_server_core::creations::check(&up.body[u.start..u.end]),
                    Err(a) => a,
                }
            }
        })
    }

    /// Remove a file no key names any more (the lock is held).
    fn forget(&self, db: &Store, sha256: &str) -> Result<(), String> {
        let n: i64 = db.with(|c| c.query_row("SELECT count(*) FROM _blobs WHERE sha256 = ?1", [sha256], |r| r.get(0)).map_err(|e| e.to_string()))??;
        if n == 0 {
            let path = self.file(sha256);
            if let Err(e) = std::fs::remove_file(&path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(format!("{}: {e}", path.display()));
            }
        }
        Ok(())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}
