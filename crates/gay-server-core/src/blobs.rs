//! The `blob` ask, checked, and what a `blob-reply` sends: shared by the
//! native server (a folder and the `_blobs` table, crates/gay-server/src/blobs.rs)
//! and the Workers module (an R2 bucket bound as `BLOBS`, in worker.js).
//!
//! - `{"blob" {"put" key "from" handle "type" t}}`: keep an upload of this
//!   request (`req.upload.handle`, a file of `req.files`) under `key`; or
//!   `{"blob" {"put" key "text" t "type" t}}` for text, or
//!   `{"blob" {"put" key "bytes" b64 "type" t}}` for bytes as base64. Answers
//!   `{"ok" true "key" k "size" n "sha256" hex}`; a put over a key replaces it.
//! - `{"blob" {"head" key}}`: `{"ok" true "size" "type" "sha256" "updated" ms}`
//! - `{"blob" {"hash" key}}`: `{"ok" true "sha256" "size"}` of the stored bytes themselves
//! - `{"blob" {"list" prefix "after" key "limit" n}}`: `{"ok" true "keys" [..] "next" key|nil}`
//! - `{"blob" {"delete" key}}`: `{"ok" true "deleted" bool}`
//! - `{"blob" {"text" key}}`: `{"ok" true "text" t}` when it is UTF-8 and
//!   no more than `limits.body-kb`
//! - `{"blob" {"read" key "start" s "end" e}}`, `{"blob" {"read-upload"
//!   handle "start" s "end" e}}`: bytes `s..e` (end exclusive; at most
//!   `limits.body-kb` of them) as base64: `{"ok" true "bytes" b64 "start" s
//!   "end" e "size" whole}`
//! - `{"blob" {"package" handle}}`: what the `.gay` uploaded as `handle`
//!   holds, checked as `gay pkg` does ([`crate::gaypkg`]): `{"ok"
//!   true "name" "version" "hash" ..}` (`package-check` in the prelude);
//!   with `"did-document" doc`, its signature is checked against the
//!   owner's DID document too
//! - `{"blob" {"creation" handle}}`: what the creation uploaded as `handle`
//!   says, and the same work packed again as base64 ([`crate::creations`],
//!   `creation-check` in the prelude)
//!
//! A missing blob answers `{"ok" false "missing" true "error" ..}`.

use crate::load::{load, RangeInput, ServerRange};
use crate::request::Upload;
use serde_json::{json, Value};

/// The longest key, in bytes.
pub const MAX_KEY: usize = 512;
/// The most keys one `list` answers.
pub const MAX_LIST: usize = 1000;

/// Where a put's bytes come from.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// An upload of this request, by handle.
    Upload(String),
    Text(String),
    /// Decoded from the ask's base64.
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Put { key: String, from: Source, content_type: Option<String> },
    Head(String),
    /// The sha256 of the stored bytes, not the one kept beside them.
    Hash(String),
    List { prefix: String, after: Option<String>, limit: usize },
    Delete(String),
    Text(String),
    Read { key: String, start: u64, end: Option<u64> },
    ReadUpload { handle: String, start: u64, end: Option<u64> },
    /// Check the `.gay` uploaded as this handle ([`crate::gaypkg`]), and
    /// its signature against `did`, its owner's DID document, when given.
    Package { handle: String, did: Option<Value> },
    /// Check the creation uploaded as this handle, and write it again ([`crate::creations`]).
    Creation(String),
}

/// A key: 1 to 512 bytes, parts between `/` not empty, `.` or `..`, no
/// leading `/`, no backslash or control characters.
pub fn check_key(k: &str) -> Result<(), String> {
    if k.is_empty() || k.len() > MAX_KEY {
        return Err(format!("a blob key is 1 to {MAX_KEY} bytes"));
    }
    if k.chars().any(|c| c.is_control() || c == '\\') {
        return Err(format!("blob key {k:?}: no backslashes or control characters"));
    }
    if k.split('/').any(|p| p.is_empty() || p == "." || p == "..") {
        return Err(format!("blob key {k:?}: parts between / can't be empty, . or .."));
    }
    Ok(())
}

fn text_of<'a>(m: &'a serde_json::Map<String, Value>, k: &str) -> Result<Option<&'a str>, String> {
    match m.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(other) => Err(format!("blob {k} wants text, not {other}")),
    }
}

pub(crate) fn whole(m: &serde_json::Map<String, Value>, k: &str) -> Result<Option<u64>, String> {
    match m.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && *f >= 0.0 && *f < 9e15).map(|f| f as u64))
            .map(Some)
            .ok_or(format!("{k} wants a whole number, not {v}")),
    }
}

fn from_base64(b: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(b).map_err(|e| format!("blob put: bytes is standard base64, as blob-read gives it: {e}"))
}

/// Check a `blob` ask's body.
pub fn parse(v: &Value) -> Result<Ask, String> {
    let wants = "blob wants {\"put\" key \"from\" handle}, {\"head\" key}, {\"hash\" key}, {\"list\" prefix}, {\"delete\" key}, {\"text\" key}, {\"read\" key}, {\"read-upload\" handle}, {\"package\" handle} or {\"creation\" handle}";
    let Value::Object(m) = v else { return Err(wants.into()) };
    let key = |k: &str| -> Result<String, String> {
        let s = text_of(m, k)?.ok_or(format!("blob {k} wants a key"))?;
        check_key(s)?;
        Ok(s.to_string())
    };
    let range = || -> Result<(u64, Option<u64>), String> {
        let start = whole(m, "start")?.unwrap_or(0);
        let end = whole(m, "end")?;
        if end.is_some_and(|e| e < start) {
            return Err("blob read: end comes before start".into());
        }
        Ok((start, end))
    };
    if m.contains_key("put") {
        let from = match (text_of(m, "from")?, text_of(m, "text")?, text_of(m, "bytes")?) {
            (Some(h), None, None) => Source::Upload(h.to_string()),
            (None, Some(t), None) => Source::Text(t.to_string()),
            (None, None, Some(b)) => Source::Bytes(from_base64(b)?),
            _ => return Err("blob put wants \"from\" an upload's handle, \"text\" or \"bytes\" (base64)".into()),
        };
        let content_type = text_of(m, "type")?.map(str::to_string);
        if content_type.as_deref().is_some_and(|t| t.is_empty() || t.len() > 255 || t.chars().any(char::is_control)) {
            return Err("blob put: type is a content type, like image/png".into());
        }
        return Ok(Ask::Put { key: key("put")?, from, content_type });
    }
    if m.contains_key("head") {
        return Ok(Ask::Head(key("head")?));
    }
    if m.contains_key("hash") {
        return Ok(Ask::Hash(key("hash")?));
    }
    if m.contains_key("delete") {
        return Ok(Ask::Delete(key("delete")?));
    }
    if m.contains_key("text") {
        return Ok(Ask::Text(key("text")?));
    }
    if m.contains_key("read") {
        let (start, end) = range()?;
        return Ok(Ask::Read { key: key("read")?, start, end });
    }
    if m.contains_key("read-upload") {
        let handle = text_of(m, "read-upload")?.ok_or("blob read-upload wants an upload's handle")?.to_string();
        let (start, end) = range()?;
        return Ok(Ask::ReadUpload { handle, start, end });
    }
    if m.contains_key("package") {
        let handle = text_of(m, "package")?.ok_or("blob package wants an upload's handle")?.to_string();
        let did = m.get("did-document").filter(|d| !d.is_null()).cloned();
        if did.as_ref().is_some_and(|d| !d.is_object()) {
            return Err("blob package: did-document is a DID document (a map)".into());
        }
        return Ok(Ask::Package { handle, did });
    }
    if m.contains_key("creation") {
        return Ok(Ask::Creation(text_of(m, "creation")?.ok_or("blob creation wants an upload's handle")?.to_string()));
    }
    if m.contains_key("list") {
        let prefix = text_of(m, "list")?.unwrap_or("").to_string();
        if prefix.len() > MAX_KEY {
            return Err(format!("blob list: a prefix is at most {MAX_KEY} bytes"));
        }
        let after = text_of(m, "after")?.map(str::to_string);
        let limit = whole(m, "limit")?.unwrap_or(MAX_LIST as u64).clamp(1, MAX_LIST as u64) as usize;
        return Ok(Ask::List { prefix, after, limit });
    }
    Err(wants.into())
}

/// A request's upload by handle.
pub fn upload<'a>(uploads: &'a [Upload], handle: &str) -> Result<&'a Upload, Value> {
    uploads.iter().find(|u| u.handle == handle).ok_or_else(|| crate::asks::failed(format!("no upload {handle:?} in this request (handles last one request)")))
}

/// The bytes a read gives, `start..end` of `size`, at most `cap` of them.
pub fn read_span(start: u64, end: Option<u64>, size: u64, cap: usize) -> (u64, u64) {
    let start = start.min(size);
    let end = end.unwrap_or(size).min(size).min(start.saturating_add(cap as u64));
    (start, end)
}

/// The answer to a read.
pub fn read_answer(bytes: &[u8], start: u64, size: u64) -> Value {
    use base64::Engine;
    json!({"ok": true, "bytes": base64::engine::general_purpose::STANDARD.encode(bytes), "start": start, "end": start + bytes.len() as u64, "size": size})
}

pub fn missing(key: &str) -> Value {
    json!({"ok": false, "missing": true, "error": format!("no blob {key:?}")})
}

/// A stored blob, as a reply needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Meta {
    pub size: u64,
    pub content_type: String,
    pub sha256: String,
}

/// What a `blob-reply` sends: status, headers, and the bytes to read
/// (`start..end`), none for a 304 or 416.
#[derive(Debug, Clone, PartialEq)]
pub struct Head {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub range: Option<(u64, u64)>,
}

/// An app's own `etag` as a header value: as it is when it is a quoted tag
/// (`"v1"`, `W/"v1"`), else in quotes. None for one that can't be a tag.
fn own_etag(v: &str) -> Option<String> {
    let v = v.trim();
    let quoted = v.strip_prefix("W/").unwrap_or(v);
    let (tag, inner) = match quoted.strip_prefix('"').and_then(|q| q.strip_suffix('"')) {
        Some(inner) => (v.to_string(), inner),
        None => (format!("\"{v}\""), v),
    };
    let fits = |c: char| c.is_ascii_graphic() && c != '"';
    (!inner.is_empty() && inner.chars().all(fits)).then_some(tag)
}

/// The reply for a stored blob: the app's own status and headers (a
/// `cache-control`, say), then, unless the app sets them, `content-type`,
/// `etag` (its sha256; none for a file with no sha256 kept, such as one put
/// in the bucket by something else), `x-content-type-options: nosniff` and
/// `content-security-policy: sandbox`; then `accept-ranges`, and the
/// request's `If-None-Match` (304) and `Range` (206, or 416 past the end)
/// answered, both by the tag the reply has.
pub fn reply_head(meta: &Meta, req_headers: &[(String, String)], status: u16, own: &[(String, String)]) -> Head {
    let own_value = |name: &str| own.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    let etag = own_value("etag").and_then(own_etag).or_else(|| (!meta.sha256.is_empty()).then(|| format!("\"{}\"", meta.sha256)));
    let mut headers: Vec<(String, String)> =
        own.iter().filter(|(k, _)| !matches!(k.as_str(), "content-type" | "etag" | "content-range" | "accept-ranges")).cloned().collect();
    if !headers.iter().any(|(k, _)| k == "cache-control") {
        headers.push(("cache-control".into(), "no-cache".into()));
    }
    // A blob's type usually comes from whoever uploaded it: never let a
    // browser guess another, and run no script an uploaded HTML or SVG
    // file holds on the app's origin (an app serving its own pages from
    // blobs sends its own content-security-policy).
    if !headers.iter().any(|(k, _)| k == "x-content-type-options") {
        headers.push(("x-content-type-options".into(), "nosniff".into()));
    }
    if !headers.iter().any(|(k, _)| k == "content-security-policy") {
        headers.push(("content-security-policy".into(), "sandbox".into()));
    }
    file_head(meta.size, own_value("content-type").unwrap_or(&meta.content_type), etag, req_headers, status, headers)
}

/// The reply for a file of `size` bytes with the tag `etag`: `headers`, then `content-type`, `etag`
/// and `accept-ranges`, with the request's `If-None-Match` and `Range` answered.
pub fn file_head(size: u64, content_type: &str, etag: Option<String>, req_headers: &[(String, String)], status: u16, mut headers: Vec<(String, String)>) -> Head {
    let get = |name: &str| req_headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    if let Some(etag) = &etag {
        headers.push(("etag".into(), etag.clone()));
    }
    headers.push(("accept-ranges".into(), "bytes".into()));
    // If-None-Match compares weakly: W/ on either side doesn't count. What is
    // in quotes is a tag, so one may hold a comma.
    let quoted = |v: &str| v.split('"').skip(1).step_by(2).map(str::to_string).collect::<Vec<_>>();
    let tag = etag.as_deref().and_then(|t| quoted(t).pop());
    let matches = get("if-none-match").is_some_and(|v| v.trim() == "*" || tag.is_some_and(|t| quoted(v).contains(&t)));
    // A reply with no body has no coding to undo.
    let bodiless = |headers: &mut Vec<(String, String)>| headers.retain(|(k, _)| k != "content-encoding");
    if matches && status == 200 {
        bodiless(&mut headers);
        return Head { status: 304, headers, range: None };
    }
    headers.push(("content-type".into(), content_type.to_string()));
    // If-Range: only a range of the same file, which a weak tag can't promise.
    let range_header = get("range").filter(|_| get("if-range").is_none_or(|v| !v.trim().starts_with("W/") && Some(v.trim()) == etag.as_deref()));
    let r = if status == 200 { load::<ServerRange>(RangeInput { header: range_header, size }).unwrap_or(ServerRange::Whole) } else { ServerRange::Whole };
    match r {
        ServerRange::Whole => Head { status, headers, range: Some((0, size)) },
        ServerRange::Part { start, end } => {
            headers.push(("content-range".into(), format!("bytes {start}-{}/{}", end - 1, size)));
            Head { status: 206, headers, range: Some((start, end)) }
        }
        ServerRange::Unsatisfiable => {
            headers.retain(|(k, _)| k != "content-type");
            bodiless(&mut headers);
            headers.push(("content-range".into(), format!("bytes */{}", size)));
            Head { status: 416, headers, range: None }
        }
    }
}
