//! Uploads: a request's picked file or multipart form, checked and read into a body.

use super::*;

/// A picked file's handle, as `open-file` `"as" "file"` answered it.
pub(crate) fn handle_of(v: &Value, what: &str) -> Result<String, Value> {
    match v.as_str() {
        Some(h) if !h.is_empty() && h.len() <= 64 && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') => Ok(h.to_string()),
        _ => Err(failed(format!("{what} wants the handle an open-file \"as\" \"file\" answered (\"file\" in its answer), not {v}"))),
    }
}

/// A content type the game gave (`"type" "image/png"`): one line of
/// printable text with a `/`.
pub(crate) fn type_of(v: Option<&Value>, what: &str) -> Result<Option<String>, Value> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(t)) if t.len() <= 128 && t.contains('/') && t.bytes().all(|b| (0x20..0x7f).contains(&b)) => Ok(Some(t.clone())),
        Some(other) => Err(failed(format!("{what} type wants a content type like \"image/png\", not {other}"))),
    }
}

/// The `"file"` or `"multipart"` of a POST, checked (no IO: the handles
/// are looked up as the request leaves).
pub(crate) fn upload_of(e: &Value) -> Result<Option<Upload>, Value> {
    let file = e.get("file").filter(|f| !f.is_null());
    let multi = e.get("multipart").filter(|f| !f.is_null());
    match (file, multi) {
        (None, None) => {
            if e.get("type").is_some_and(|t| !t.is_null()) {
                return Err(failed("\"type\" goes with \"file\" (the engine sets a JSON or form body's type itself)"));
            }
            Ok(None)
        }
        (Some(_), Some(_)) => Err(failed("a post sends one of body, form, file or multipart")),
        (Some(f), None) => Ok(Some(Upload::File { file: handle_of(f, "file")?, kind: type_of(e.get("type"), "the file's")? })),
        (None, Some(m)) => {
            let Value::Object(m) = m else { return Err(failed("multipart wants a map of fields")) };
            let (mut parts, mut text, mut files) = (Vec::new(), 0, 0);
            for (k, v) in m {
                if k.is_empty() || k.chars().any(char::is_control) {
                    return Err(failed(format!("bad multipart field name {k:?}")));
                }
                let list = match v {
                    Value::Array(items) => items.as_slice(),
                    one => std::slice::from_ref(one),
                };
                for v in list {
                    let value = match v {
                        Value::Null => continue,
                        Value::String(t) => PartValue::Text(t.clone()),
                        Value::Number(_) | Value::Bool(_) => PartValue::Text(v.to_string()),
                        Value::Object(o) if o.contains_key("file") => {
                            if let Some(extra) = o.keys().find(|k| !matches!(k.as_str(), "file" | "name" | "type")) {
                                return Err(failed(format!("multipart field {k:?}: a file part has file, name and type, not {extra:?}")));
                            }
                            let name = match o.get("name") {
                                None | Some(Value::Null) => None,
                                Some(Value::String(n)) if !n.is_empty() && n.len() <= 255 && !n.chars().any(char::is_control) => Some(n.clone()),
                                Some(other) => return Err(failed(format!("multipart field {k:?}: name wants a file name, not {other}"))),
                            };
                            files += 1;
                            PartValue::File { file: handle_of(&o["file"], &format!("multipart field {k:?}"))?, name, kind: type_of(o.get("type"), &format!("multipart field {k:?}:"))? }
                        }
                        _ => return Err(failed(format!("multipart field {k:?} wants text, a number, true/false or {{\"file\" handle}}"))),
                    };
                    if let PartValue::Text(t) = &value {
                        text += k.len() + t.len();
                    }
                    parts.push(Part { name: k.clone(), value });
                }
            }
            if files > MAX_PARTS {
                return Err(failed(format!("multipart sends at most {MAX_PARTS} files, not {files}")));
            }
            if text > MAX_REQUEST {
                return Err(failed(format!("multipart's text is {} KB, more than {} KB", text >> 10, MAX_REQUEST >> 10)));
            }
            Ok(Some(Upload::Multipart(parts)))
        }
    }
}

/// An upload as JSON, for the browser (web/http.js builds the body):
/// `{"file" h "type" t}` or `{"multipart" [[name {"text" s}|{"file" h "name" n "type" t}] ...]}`.
#[allow(dead_code)] // the browser's (web/engine/src/http.rs)
pub fn upload_json(u: &Upload) -> Value {
    match u {
        Upload::File { file, kind } => json!({"file": file, "type": kind}),
        Upload::Multipart(parts) => json!({"multipart": parts.iter().map(|p| match &p.value {
            PartValue::Text(t) => json!([p.name, {"text": t}]),
            PartValue::File { file, name, kind } => json!([p.name, {"file": file, "name": name, "type": kind}]),
        }).collect::<Vec<_>>()}),
    }
}

/// The content type of a file called `name`, by its extension, for an
/// upload the game gave no `"type"`.
pub fn guess_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "zip" | "gay" => "application/zip",
        "pdf" => "application/pdf",
        "json" => "application/json",
        "yaml" | "yml" => "application/yaml",
        "txt" | "md" => "text/plain",
        "csv" => "text/csv",
        _ => "application/octet-stream",
    }
}

/// Where a picked file is, by its handle (crates/gay-desktop/src/file_dialogs.rs `picked`, set by
/// the desktop binary). Unset, uploads fail.
pub static PICKED: std::sync::OnceLock<fn(&str) -> Option<std::path::PathBuf>> = std::sync::OnceLock::new();

/// A picked file's bytes and name ([`PICKED`]).
#[cfg(not(target_arch = "wasm32"))]
pub fn picked_bytes(handle: &str) -> Result<(Vec<u8>, String), String> {
    let path = PICKED.get().and_then(|find| find(handle)).ok_or_else(|| format!("no picked file {handle:?} (handles last until the game closes; pick it again with open-file \"as\" \"file\")"))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let size = std::fs::metadata(&path).map_err(|e| format!("the picked file {name}: {e}"))?.len();
    if size > MAX_UPLOAD {
        return Err(format!("the picked file {name} is {} MB, more than {} MB", size >> 20, MAX_UPLOAD >> 20));
    }
    // Read no more than the cap, should the file have grown since.
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(&path).map_err(|e| format!("the picked file {name}: {e}"))?, MAX_UPLOAD + 1), &mut bytes).map_err(|e| format!("the picked file {name}: {e}"))?;
    if bytes.len() as u64 > MAX_UPLOAD {
        return Err(format!("the picked file {name} is more than {} MB", MAX_UPLOAD >> 20));
    }
    Ok((bytes, name))
}

/// Reads a picked file by its handle: its bytes and name.
#[cfg(not(target_arch = "wasm32"))]
pub type ReadPicked<'a> = &'a dyn Fn(&str) -> Result<(Vec<u8>, String), String>;

/// The body and content type of an upload, its files read now.
#[cfg(not(target_arch = "wasm32"))]
pub fn upload_body(u: &Upload, read: ReadPicked<'_>) -> Result<(String, Vec<u8>), String> {
    match u {
        Upload::File { file, kind } => {
            let (bytes, name) = read(file)?;
            Ok((kind.clone().unwrap_or_else(|| guess_type(&name).to_string()), bytes))
        }
        Upload::Multipart(parts) => {
            use std::hash::{BuildHasher, Hasher};
            let salt = std::collections::hash_map::RandomState::new().build_hasher().finish();
            let boundary = format!("----gay-engine-{salt:016x}");
            // Quotes and line breaks in names are escaped as browsers do.
            let quote = |s: &str| s.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A");
            let mut body = Vec::new();
            for p in parts {
                body.extend_from_slice(format!("--{boundary}\r\ncontent-disposition: form-data; name=\"{}\"", quote(&p.name)).as_bytes());
                match &p.value {
                    PartValue::Text(t) => {
                        body.extend_from_slice(b"\r\n\r\n");
                        body.extend_from_slice(t.as_bytes());
                    }
                    PartValue::File { file, name, kind } => {
                        let (bytes, own) = read(file)?;
                        let name = name.clone().unwrap_or(own);
                        let kind = kind.clone().unwrap_or_else(|| guess_type(&name).to_string());
                        body.extend_from_slice(format!("; filename=\"{}\"\r\ncontent-type: {kind}\r\n\r\n", quote(&name)).as_bytes());
                        body.extend_from_slice(&bytes);
                        if body.len() as u64 > MAX_UPLOAD + MAX_REQUEST as u64 {
                            return Err(format!("the multipart body is more than {} MB", MAX_UPLOAD >> 20));
                        }
                    }
                }
                body.extend_from_slice(b"\r\n");
            }
            body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
            Ok((format!("multipart/form-data; boundary={boundary}"), body))
        }
    }
}

/// `"form" {name value}` as an application/x-www-form-urlencoded body, in
/// the map's order: values are text, numbers or true/false (a list sends
/// the name once per item); nil leaves the field out.
pub(crate) fn form_body(form: &Value) -> Result<String, Value> {
    let Value::Object(m) = form else { return Err(failed("form wants a map of fields")) };
    let mut out = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in m {
        let list = match v {
            Value::Array(items) => items.as_slice(),
            one => std::slice::from_ref(one),
        };
        for v in list {
            match v {
                Value::Null => {}
                Value::String(t) => {
                    out.append_pair(k, t);
                }
                Value::Number(_) | Value::Bool(_) => {
                    out.append_pair(k, &v.to_string());
                }
                _ => return Err(failed(format!("form field {k:?} wants text, a number or true/false"))),
            }
        }
    }
    Ok(out.finish())
}

/// A name a pack loaded with `"as" "pack"` can have: a package name
/// (crates/gay-formats/src/package.rs `valid_name`).
pub(crate) fn pack_name_ok(n: &str) -> bool {
    let mut c = n.chars();
    c.next().is_some_and(|f| f.is_ascii_alphanumeric()) && c.all(|ch| ch.is_ascii_alphanumeric() || "-_.".contains(ch)) && n.len() <= 64
}
