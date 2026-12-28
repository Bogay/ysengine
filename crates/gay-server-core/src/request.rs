//! A request as the app sees it: plain data built from what came in.

use crate::config::AppConfig;
use crate::load::{body_is_text, load, BodyKind, RequestInput, ServerCookies, ServerRequest};
use crate::router::UploadRule;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

/// What came in, before it is data.
pub struct Incoming<'a> {
    pub method: &'a str,
    /// Path and query, as sent.
    pub target: &'a str,
    /// Lowercased names, in order; a name sent twice is joined with ", ".
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
    pub ip: String,
    pub id: String,
    /// Milliseconds since 1970.
    pub now: u64,
    pub env: &'a Map<String, Value>,
    /// The handles of the app's secrets ([`crate::secrets::Secrets::handles`]).
    pub secrets: &'a Map<String, Value>,
    /// What the route says about uploads ([`crate::router::upload_rule`]).
    pub upload: UploadRule,
    /// The body limits (`limits.body-kb`, `limits.upload-mb`).
    pub config: &'a AppConfig,
}

/// An upload's bytes, `body[start..end]`, which the app names by `handle`
/// (in `req.upload` or `req.files`). The host keeps them while the request
/// lasts.
#[derive(Debug, Clone, PartialEq)]
pub struct Upload {
    pub handle: String,
    pub start: usize,
    pub end: usize,
    pub content_type: String,
    /// Hex.
    pub sha256: String,
}

/// The request map, and where its uploads are in the body.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub req: Map<String, Value>,
    pub uploads: Vec<Upload>,
}

/// The largest body a request may have, in bytes: `limits.upload-mb` for
/// an upload (a body that isn't text, multipart, or any body on an
/// `upload: true` route), or less where the route's `upload-mb` says so;
/// `limits.body-kb` for the rest.
pub fn body_limit(config: &AppConfig, content_type: Option<&str>, upload: UploadRule) -> usize {
    if upload.any_body || !body_is_text(content_type) { upload_mb(config, upload) << 20 } else { config.body_kb << 10 }
}

fn upload_mb(config: &AppConfig, upload: UploadRule) -> usize {
    upload.max_mb.map_or(config.upload_mb, |n| n.min(config.upload_mb))
}

/// The 413 a body past [`body_limit`] gets.
pub fn too_big(config: &AppConfig, content_type: Option<&str>, upload: UploadRule) -> String {
    if upload.any_body || !body_is_text(content_type) {
        let mb = upload_mb(config, upload);
        let whose = if mb < config.upload_mb { "the route's upload-mb" } else { "app.yaml limits.upload-mb" };
        format!("the upload is more than {mb} MB ({whose})")
    } else {
        format!("the body is more than {} KB (app.yaml limits.body-kb)", config.body_kb)
    }
}

/// The request map handed to the app: method, path, query, headers, cookies,
/// body (and text, body-error), upload or files, ip, id, now, env, secrets. `params`
/// comes from the route. An error is its status (400, or 413 past a limit)
/// and why.
pub fn build(i: &Incoming) -> Result<Built, (u16, String)> {
    let content_type = i.headers.iter().find(|(k, _)| k == "content-type").map(|(_, v)| v.as_str());
    if i.body.len() > body_limit(i.config, content_type, i.upload) {
        return Err((413, too_big(i.config, content_type, i.upload)));
    }
    let ServerRequest { req: v, kind } = load::<ServerRequest>(RequestInput { target: i.target, content_type, body: i.body, upload: i.upload.any_body })
        .map_err(|e| (400, e.0))?;
    let Value::Object(mut m) = v else { unreachable!("a ServerRequest is a map") };
    let mut uploads = Vec::new();
    let mut add = |start: usize, end: usize, content_type: &str| {
        let up = Upload {
            handle: format!("upload-{}", uploads.len()),
            start,
            end,
            content_type: content_type.to_string(),
            sha256: crate::crypto::hex(&Sha256::digest(&i.body[start..end])),
        };
        let shown = json!({"size": end - start, "type": up.content_type, "sha256": up.sha256, "handle": up.handle});
        uploads.push(up);
        shown
    };
    match kind {
        BodyKind::Data => {}
        BodyKind::Upload => {
            let ct = content_type.map(str::trim).filter(|t| !t.is_empty()).unwrap_or("application/octet-stream");
            m.insert("upload".into(), add(0, i.body.len(), ct));
        }
        BodyKind::Files(files) => {
            // The text fields are text in YS: body-kb holds for them too.
            let text: usize = m.get("body").and_then(Value::as_object).map(|f| f.iter().map(|(k, v)| k.len() + v.to_string().len()).sum()).unwrap_or(0);
            if text > i.config.body_kb << 10 {
                return Err((413, format!("the form's text fields are more than {} KB (app.yaml limits.body-kb)", i.config.body_kb)));
            }
            let list = files
                .iter()
                .map(|f| {
                    let mut shown = add(f.start, f.end, &f.content_type);
                    shown["name"] = json!(f.name);
                    shown["filename"] = json!(f.filename);
                    shown
                })
                .collect();
            m.insert("files".into(), Value::Array(list));
        }
    }
    let mut headers = Map::new();
    // HTTP/2 may split Cookie into several fields; they join with "; ".
    let cookie = i.headers.iter().filter(|(k, _)| k == "cookie").map(|(_, v)| v.as_str()).collect::<Vec<_>>().join("; ");
    let ServerCookies(cookies) = load::<ServerCookies>(&cookie).map_err(|e| (400, e.0))?;
    for (k, v) in i.headers {
        match headers.get_mut(k) {
            Some(Value::String(old)) => {
                old.push_str(", ");
                old.push_str(v);
            }
            _ => {
                headers.insert(k.clone(), Value::String(v.clone()));
            }
        }
    }
    m.insert("method".into(), Value::String(i.method.to_ascii_uppercase()));
    m.insert("headers".into(), Value::Object(headers));
    m.insert("cookies".into(), Value::Object(cookies));
    m.insert("ip".into(), Value::String(i.ip.clone()));
    m.insert("id".into(), Value::String(i.id.clone()));
    m.insert("now".into(), serde_json::json!(i.now));
    m.insert("env".into(), Value::Object(i.env.clone()));
    m.insert("secrets".into(), Value::Object(i.secrets.clone()));
    Ok(Built { req: m, uploads })
}
